// The background app: owns the server's process and answers the screen's app.
using System;
using System.IO;
using System.Runtime.InteropServices;
using Tizen.Applications;

namespace Seedpipe
{
    internal sealed class Program : ServiceApplication
    {
        private Engine engine;
        private Control control;

        protected override void OnCreate()
        {
            base.OnCreate();
            var program = ApplicationInfo.ExecutablePath;
            engine = new Engine(string.IsNullOrEmpty(program) ? AppContext.BaseDirectory : Path.GetDirectoryName(program),
                DirectoryInfo.Resource, DirectoryInfo.Data, new[] { DirectoryInfo.Cache, "/tmp" });
            engine.Extra = Library;
            control = new Control(engine);
            control.Listen();
        }

        protected override void OnTerminate()
        {
            engine.Note("the TV ends the app's service");
            base.OnTerminate();
        }

        protected override void OnLowMemory(LowMemoryEventArgs e)
        {
            engine.Note("the TV is low on memory: " + e.LowMemoryStatus);
            base.OnLowMemory(e);
        }

        // Whether the TV lets the app load a library of its own: the way to run
        // the server if it lets it start no program.
        private static string Library()
        {
            try { return seedpipe_probe() == 7373 ? "ok" : "wrong answer"; }
            catch (Exception e) { return e.GetType().Name + ": " + e.Message; }
        }

        [DllImport("libseedpipe-probe.so")]
        private static extern int seedpipe_probe();

        private static void Main(string[] args)
        {
            new Program().Run(args);
        }
    }
}
