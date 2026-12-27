using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

namespace Seedpipe
{
    // Starts programs, in place of .NET's Process, which is no use in a TV's app:
    //
    // - The app's main loop on the TV waits for every child too, and whoever comes
    //   first gets its exit code. Process then never sees the end, or ends the
    //   whole app ("Error while reaping child"). Here a program has ended when it
    //   has closed its output, and its exit code may stay unknown.
    // - The TV ends an app together with its process group, and Process leaves a
    //   child in that group. Here each one gets a session of its own.
    internal static class Spawn
    {
        public const int Unknown = -1; // an exit code that the main loop took
        private const short SETSIGDEF = 0x04, SETSIGMASK = 0x08, SETSID = 0x80;
        private const int O_WRONLY = 1, O_CREAT = 0x40, O_APPEND = 0x400, O_CLOEXEC = 0x80000;
        private const int EINTR = 4;

        [DllImport("libc")] private static extern int posix_spawnattr_init(byte[] attributes);
        [DllImport("libc")] private static extern int posix_spawnattr_setflags(byte[] attributes, short flags);
        [DllImport("libc")] private static extern int posix_spawnattr_setsigdefault(byte[] attributes, byte[] signals);
        [DllImport("libc")] private static extern int posix_spawnattr_setsigmask(byte[] attributes, byte[] signals);
        [DllImport("libc")] private static extern int posix_spawn_file_actions_init(IntPtr actions);
        [DllImport("libc")] private static extern int posix_spawn_file_actions_addopen(IntPtr actions, int descriptor, string file, int flags, uint mode);
        [DllImport("libc")] private static extern int posix_spawn_file_actions_adddup2(IntPtr actions, int from, int to);
        [DllImport("libc")] private static extern int posix_spawn_file_actions_destroy(IntPtr actions);
        [DllImport("libc")] private static extern int posix_spawn(out int pid, string file, IntPtr actions, byte[] attributes, string[] arguments, string[] environment);
        [DllImport("libc")] private static extern int sigfillset(byte[] signals);
        [DllImport("libc")] private static extern int sigemptyset(byte[] signals);
        [DllImport("libc", SetLastError = true)] private static extern int pipe2(int[] ends, int flags);
        [DllImport("libc")] private static extern int close(int descriptor);
        [DllImport("libc", SetLastError = true)] private static extern int waitpid(int pid, out int status, int options);

        // Held while a program starts, and while one is written: a child has every
        // open file for a moment, and a program that is open for writing won't run.
        public static readonly object Starting = new object();

        // How many exit codes there were, and how many of them the main loop took.
        public static int Ended, Taken;

        internal sealed class Result
        {
            public string Problem; // it did not run, or not to its end
            public int Code = Unknown;
            public string Said = ""; // on both outputs
        }

        // Runs a program to its end.
        public static async Task<Result> Run(int millis, string file, IEnumerable<string> arguments, IDictionary<string, string> environment)
        {
            var ends = new int[2];
            if (pipe2(ends, O_CLOEXEC) != 0) return new Result { Problem = "errno " + Marshal.GetLastWin32Error() + " for a pipe" };
            var (pid, error) = Start(file, arguments, environment, null, ends[1]);
            close(ends[1]);
            using (var output = new FileStream(new SafeFileHandle((IntPtr)ends[0], true), FileAccess.Read, 4096, false))
            {
                if (error != 0) return new Result { Problem = "errno " + error };
                var said = new StringBuilder();
                var reading = Task.Factory.StartNew(() =>
                {
                    using (var reader = new StreamReader(output, Encoding.UTF8, false, 4096, true))
                        for (var line = reader.ReadLine(); line != null; line = reader.ReadLine()) lock (said) said.Append(line).Append('\n');
                }, TaskCreationOptions.LongRunning);
                var late = await Task.WhenAny(reading, Task.Delay(millis)) != reading;
                if (late) Files.Signal(-pid, Files.SIGKILL);
                await Task.WhenAny(reading, Task.Delay(2000));
                var end = End(pid);
                await Task.WhenAny(end, Task.Delay(2000));
                lock (said)
                    return new Result { Problem = late ? "no answer" : null, Code = end.IsCompleted ? end.Result : Unknown, Said = said.ToString().Trim() };
            }
        }

        // Starts a program that goes on without this app, and adds what it says to
        // `log`. The pid and 0, or the errno.
        public static (int pid, int error) Start(string file, IEnumerable<string> arguments, IDictionary<string, string> environment, string log)
        {
            return Start(file, arguments, environment, log, -1);
        }

        private static (int pid, int error) Start(string file, IEnumerable<string> arguments, IDictionary<string, string> environment, string log, int pipe)
        {
            // Larger than glibc's structures, which .NET knows nothing about.
            var attributes = new byte[1024];
            var signals = new byte[256];
            var actions = Marshal.AllocHGlobal(1024);
            try
            {
                posix_spawnattr_init(attributes);
                posix_spawnattr_setflags(attributes, SETSIGDEF | SETSIGMASK | SETSID);
                // .NET ignores some signals, and a child would too.
                sigfillset(signals);
                posix_spawnattr_setsigdefault(attributes, signals);
                sigemptyset(signals);
                posix_spawnattr_setsigmask(attributes, signals);
                posix_spawn_file_actions_init(actions);
                posix_spawn_file_actions_addopen(actions, 0, "/dev/null", 0, 0);
                if (log == null) posix_spawn_file_actions_adddup2(actions, pipe, 1);
                else posix_spawn_file_actions_addopen(actions, 1, log, O_WRONLY | O_CREAT | O_APPEND, 0x180); // 0600
                posix_spawn_file_actions_adddup2(actions, 1, 2);
                int pid, error;
                lock (Starting)
                    error = posix_spawn(out pid, file, actions, attributes, arguments.Prepend(file).Append(null).ToArray(),
                        environment.Select(e => e.Key + "=" + e.Value).Append(null).ToArray());
                posix_spawn_file_actions_destroy(actions);
                return error == 0 ? (pid, 0) : (0, error);
            }
            finally { Marshal.FreeHGlobal(actions); }
        }

        // Waits for the child. How it ended, as a shell says it: 137 is a kill.
        public static Task<int> End(int pid)
        {
            return Task.Factory.StartNew(() =>
            {
                while (true)
                {
                    if (waitpid(pid, out var status, 0) == pid)
                    {
                        System.Threading.Interlocked.Increment(ref Ended);
                        return (status & 0x7F) == 0 ? (status >> 8) & 0xFF : 128 + (status & 0x7F);
                    }
                    if (Marshal.GetLastWin32Error() == EINTR) continue;
                    System.Threading.Interlocked.Increment(ref Ended);
                    System.Threading.Interlocked.Increment(ref Taken);
                    return Unknown;
                }
            }, TaskCreationOptions.LongRunning);
        }
    }
}
