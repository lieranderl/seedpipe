using System;
using System.IO;
using System.Runtime.InteropServices;

namespace Seedpipe
{
    internal static class Files
    {
        [DllImport("libc", SetLastError = true)]
        private static extern int chmod(string path, uint mode);

        [DllImport("libc", SetLastError = true)]
        private static extern int kill(int pid, int signal);

        public const int SIGKILL = 9;
        public const int SIGTERM = 15;

        public static string Read(string file)
        {
            try { return File.ReadAllText(file); }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException) { return null; }
        }

        // Null when it worked, else the errno.
        public static string Mode(string file, uint mode)
        {
            return chmod(file, mode) == 0 ? null : "errno " + Marshal.GetLastWin32Error();
        }

        public static void WritePrivate(string file, string text)
        {
            File.WriteAllText(file + ".new", "");
            Mode(file + ".new", 0x180); // 0600
            File.WriteAllText(file + ".new", text);
            File.Move(file + ".new", file, true);
        }

        public static void Remove(string file)
        {
            try { File.Delete(file); }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException) { /* stays */ }
        }

        public static bool Signal(int pid, int signal)
        {
            return kill(pid, signal) == 0;
        }
    }
}
