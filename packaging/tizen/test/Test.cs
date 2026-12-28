// Takes the service's engine through what happens on a TV, without one: start,
// status, stop, a crash, the TV ending the service, an update and the report.
//
//   dotnet run --project packaging/tizen/test -- UNPACKED_TPK
//
// The package's servers need an ARM machine or qemu's binfmt handler, and the
// first one an ARM C library: see README.md.
using System;
using System.Collections;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net.Http;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace Seedpipe
{
    internal static class Test
    {
        private static int failures;
        private const string Drawn =
            "111111100110001100011001101111111\n" +
            "100000101011110111010101001000001\n" +
            "101110100000100110011001001011101\n" +
            "101110100101010101000101001011101\n" +
            "101110101001100000000100001011101\n" +
            "100000100110000000100100001000001\n" +
            "111111101010101010101010101111111\n" +
            "000000000001111011101100100000000\n" +
            "101010100000110111110111000010010\n" +
            "111110010011100000100000001100001\n" +
            "001111100101010001001100010100101\n" +
            "111001000000100100010001000010000\n" +
            "101101111101000100000000111001011\n" +
            "010100001110010101010001010100101\n" +
            "110111100100110001100100101011111\n" +
            "110000000110100101110101000000010\n" +
            "000011110101101011100111001000100\n" +
            "000011011011110011100110001100011\n" +
            "101100111001011000101010111100111\n" +
            "010101010111101111110110100010010\n" +
            "100111111100010010101011111011011\n" +
            "001111001101001111111111110001011\n" +
            "100110111000000111011010000101111\n" +
            "011001000000111011101110100100001\n" +
            "100010100001100101110110111110100\n" +
            "000000001110100010100001100011011\n" +
            "111111100011000001000101101010111\n" +
            "100000100010001010010001100011001\n" +
            "101110101011110100000000111111010\n" +
            "101110100001001101010001110111011\n" +
            "101110101001111001100100110010001\n" +
            "100000100110110101110101000110010\n" +
            "111111101110010011100111100000111";

        private static void Check(string what, bool good, object got = null)
        {
            if (!good) failures++;
            Console.WriteLine((good ? "ok    " : "FAIL  ") + what + (good ? "" : ": " + (got is Dictionary<string, object> d ? JsonSerializer.Serialize(d) : got)));
        }

        private static async Task<Dictionary<string, object>> Until(Engine engine, string state, int seconds = 40)
        {
            Dictionary<string, object> now = null;
            for (var i = 0; i < seconds * 4; i++)
            {
                now = await engine.Status();
                if ((string)now["state"] == state) return now;
                await Task.Delay(250);
            }
            return now;
        }

        private static async Task<int> Main(string[] args)
        {
            TakeExitCodes();
            if (args.Length > 1) return await Service(args);
            var package = Path.GetFullPath(args[0]);
            var root = Directory.CreateDirectory(Path.Combine(Path.GetTempPath(), "seedpipe-tizen-" + Engine.Random(6))).FullName;
            var data = Directory.CreateDirectory(Path.Combine(root, "data")).FullName;
            var cache = Directory.CreateDirectory(Path.Combine(root, "cache")).FullName;
            Engine Make(string bin = null) => new Engine(bin ?? Path.Combine(package, "bin"), Path.Combine(package, "res"), data, new[] { cache });

            var engine = Make();
            Check("stopped at first", (string)(await engine.Status())["state"] == "stopped");
            var started = await engine.Start();
            Check("starts", (string)started["state"] == "starting", started);
            var now = await Until(engine, "running");
            Check("runs", (string)now["state"] == "running", now);
            Check("says its address, token and memory", ((List<string>)now["lan"]).Count > 0 && ((string)now["token"]).Length == 9 && ((string)now["memory"]).EndsWith("kB"), now);
            var pid = Pid(data);
            Check("saves a film's position every 5 minutes", File.ReadAllText("/proc/" + pid + "/environ").Split('\0').Contains("SEEDPIPE_SAVE_EVERY=5"));
            var ports = await Ports((string)now["token"]);
            Check("UPnP and NAT-PMP are on and can be changed", ports == "True True ", ports);
            Check("a second start leaves it", (string)(await engine.Start())["state"] == "running" && Pid(data) == pid);

            using (var http = new HttpClient())
            {
                var control = new Control(engine);
                control.Listen();
                var refused = await http.GetAsync("http://127.0.0.1:7374/status");
                Check("no key, no answer", (int)refused.StatusCode == 403);
                http.DefaultRequestHeaders.Add("X-Seedpipe-Key", File.ReadAllText(Path.Combine(data, "control-key")));
                var said = JsonDocument.Parse(await http.GetStringAsync("http://127.0.0.1:7374/status")).RootElement;
                Check("answers the screen's app", said.GetProperty("state").GetString() == "running" && said.GetProperty("outdated").ToString() == "False", said);
                Check("the web console is there", (await http.GetAsync("http://127.0.0.1:7373/ui")).IsSuccessStatusCode);

                async Task<JsonElement> Pair() => JsonDocument.Parse(await (await http.PostAsync("http://127.0.0.1:7374/pair", null)).Content.ReadAsStringAsync()).RootElement;
                var lan = ((List<string>)now["lan"])[0];
                async Task<string> Redeem(string code)
                {
                    await Task.Delay(1100); // the server takes one guess a second
                    var answer = await http.PostAsync("http://" + lan + ":7373/api/v1/pairing/redeem", new StringContent("{\"code\":\"" + code + "\"}", System.Text.Encoding.UTF8, "application/json"));
                    return (int)answer.StatusCode + " " + await answer.Content.ReadAsStringAsync();
                }
                var older = (await Pair()).GetProperty("code").GetString();
                var pair = await Pair();
                var newer = pair.GetProperty("code").GetString();
                Check("makes a phone's address and QR code", pair.GetProperty("url").GetString() == "http://" + lan + ":7373/ui#code=" + newer && pair.GetProperty("qr").GetArrayLength() == 33, pair);
                Check("a new code replaces the old one", (await Redeem(older)).StartsWith("403"));
                Check("a code signs in once", (await Redeem(newer)).Contains((string)now["token"]) && (await Redeem(newer)).StartsWith("403"));
                // Made by another encoder (Nayuki's qrcodegen, with mask 0).
                Check("draws a QR code as others do", string.Join("\n", Qr.Encode("http://192.168.1.100:7373/ui#code=ABCD-EFGH")) == Drawn && Qr.Encode(new string('x', 63)) == null);
                newer = (await Pair()).GetProperty("code").GetString();
                var settings = Path.Combine(data, "config.json");
                var kept = File.ReadAllText(settings);
                File.WriteAllText(settings, kept.Replace("\"web_ui\": true", "\"web_ui\": false"));
                Check("no code without the web console", File.ReadAllText(settings) != kept && (await Pair()).ToString() == "{}");
                File.WriteAllText(settings, kept);

                // A film that nobody has: the server gives up after 30 s.
                // Private, so without the DHT: peers there claim to have any torrent.
                http.DefaultRequestHeaders.Add("X-Seedpipe-Token", (string)now["token"]);
                var film = new StringContent("d4:infod6:lengthi1e4:name4:Film12:piece lengthi16384e6:pieces20:" + new string('x', 20) + "7:privatei1eee",
                    System.Text.Encoding.ASCII, "application/x-bittorrent");
                var added = await http.PostAsync("http://127.0.0.1:7373/api/v1/torrents", film);
                var hash = JsonDocument.Parse(await added.Content.ReadAsStringAsync()).RootElement.GetProperty("info_hash").GetString();
                var failed = false;
                try { await http.GetByteArrayAsync("http://127.0.0.1:7373/stream/" + hash + "/0"); } catch (Exception e) when (e is HttpRequestException || e is IOException) { failed = true; }
                await http.DeleteAsync("http://127.0.0.1:7373/api/v1/torrents/" + hash);
                // A player that tries again is a new stream each time.
                File.AppendAllText(Path.Combine(data, "seedpipe.log"), "2026-12-27T00:56:01.0Z  WARN stuck holders=0 stream=1\n" +
                    "2026-12-27T00:56:32.0Z  WARN stuck holders=0 stream=22\n2026-12-27T00:57:03.0Z  WARN stuck holders=1 stream=22\n");

                var report = await http.GetStringAsync("http://127.0.0.1:7374/report");
                Console.WriteLine(report);
                Check("the report hides the token and a phone's code", !report.Contains((string)now["token"]) && !report.Contains(newer) && report.Contains("State: running"));
                Check("the report says why a film stopped", failed && report.Contains("stream_stall_failures_total{cause=\"no_holder\"} 1") && report.Contains("stream_watchdog_escalations_total{level=\"3\"} 1"));
                Check("the same line of two streams is there once", report.Contains("\n(2 times) 2026-12-27T00:56:32.0Z  WARN stuck holders=0 stream=22") &&
                    report.Contains("\n2026-12-27T00:57:03.0Z  WARN stuck holders=1 stream=22"));
                Check("and copies no server without need", report.Contains("bin/seedpipe: ok") && !report.Contains(data + "/seedpipe"));
            }

            // The TV ends an app by its process group.
            await engine.Stop();
            var own = Environment.GetEnvironmentVariables().Cast<DictionaryEntry>().ToDictionary(v => (string)v.Key, v => (string)v.Value);
            var host = Process.GetCurrentProcess().MainModule.FileName;
            var (service, _) = Spawn.Start(host, (Path.GetFileName(host) == "dotnet" ? new[] { typeof(Test).Assembly.Location } : new string[0])
                .Concat(new[] { package, data, cache }), own, Path.Combine(root, "service.log"));
            engine = Make();
            now = await Until(engine, "running");
            pid = Pid(data);
            Check("runs from a service of its own", (string)now["state"] == "running", now);
            Files.Signal(-service, Files.SIGKILL);
            await Task.Delay(1000);
            now = await engine.Status();
            Check("the server outlives the service's group", !Files.Signal(service, 0) && (string)now["state"] == "running" && Pid(data) == pid, now);

            var log = Path.Combine(data, "seedpipe.log");
            File.AppendAllText(log, new string('x', 1000001) + "\nWARN slow torrent=Some Film (2024) file=0 peer=203.0.113.9:6881\n");
            for (var i = 0; i < 24 && new FileInfo(log).Length > 1000000; i++) await Task.Delay(500);
            Check("a long log starts over under a running server", new FileInfo(log).Length < 1000000 && new FileInfo(log + ".old").Length > 1000000);

            File.AppendAllText(log, "WARN slow torrent=Some Film (2024) file=0 peer=203.0.113.9:6881\n");
            Files.Signal(pid, Files.SIGKILL);
            now = await Until(engine, "crashed", 5);
            Check("a killed server counts as crashed", (string)now["state"] == "crashed", now);
            Check("the screen names no torrent", ((string)now["log"]).Contains("WARN slow torrent=… file=0 peer=x.x.x.x:6881"), now);
            await Task.Delay(500);
            Check("the log says so without the service", File.ReadAllLines(log).Last().EndsWith(" ended: 137"));
            await engine.Start();
            now = await Until(engine, "running");
            Check("starts again after that", (string)now["state"] == "running" && Pid(data) != pid, now);

            var file = Path.Combine(data, "run.json");
            File.WriteAllText(file, File.ReadAllText(file).Replace(" (", " (0"));
            // With the settings that it made up to 1.7.0.
            var config = Path.Combine(data, "config.json");
            var made = File.ReadAllText(config);
            File.WriteAllText(config, made.Replace("{", "{\n  \"no_upnp\": true,\n  \"no_natpmp\": true,"));
            pid = Pid(data);
            Check("sees another package's server", (bool)(await engine.Status())["outdated"]);
            await engine.Start();
            now = await Until(engine, "running");
            Check("replaces it", (string)now["state"] == "running" && Pid(data) != pid && !(bool)now["outdated"], now);
            Check("and frees its UPnP and NAT-PMP switches", File.ReadAllText(config) == made && await Ports((string)now["token"]) == "True True ", File.ReadAllText(config));

            // The TV deletes the app and its data, and leaves the server running.
            var token = (string)now["token"];
            pid = Pid(data);
            var away = Path.Combine(root, "away");
            Directory.Move(data, away);
            Directory.CreateDirectory(data);
            engine = Make();
            now = await engine.Status();
            Check("sees a removed app's server", (string)now["state"] == "stopped" && (bool)now["outdated"] && Files.Signal(pid, 0), now);
            await engine.Start();
            now = await Until(engine, "running");
            Check("a new installation replaces it", (string)now["state"] == "running" && (string)now["token"] != token && Pid(data) != pid && !Files.Signal(pid, 0), now);
            Directory.Delete(away, true);

            pid = Pid(data);
            Files.Signal(pid, 19); // SIGSTOP: it holds the port and answers nothing
            Directory.Move(data, away);
            Directory.CreateDirectory(data);
            engine = Make();
            await engine.Start();
            now = await Until(engine, "running");
            Check("even one that hangs", (string)now["state"] == "running" && Pid(data) != pid && !Files.Signal(pid, 0), now);
            Directory.Delete(away, true);

            pid = Pid(data);
            Directory.Move(data, away);
            await Task.Delay(12000);
            Directory.Move(away, data);
            await Task.Delay(6000);
            Check("the server outlives an update", (string)(await engine.Status())["state"] == "running" && Files.Signal(pid, 0));
            Directory.Move(data, away);
            var seconds = 0;
            for (; seconds < 60 && Files.Signal(pid, 0); seconds++) await Task.Delay(1000);
            Check("but not its app", seconds > 20 && seconds < 45, seconds + " s");
            if (Directory.Exists(data)) Directory.Delete(data, true);
            Directory.Move(away, data);
            await engine.Start();
            now = await Until(engine, "running");

            var stopped = await engine.Stop();
            Check("stops", (string)stopped["state"] == "stopped", stopped);

            var early = engine.Start();
            await Until(engine, "running");
            var done = early.IsCompleted;
            stopped = await engine.Stop();
            await engine.Start();
            now = await Until(engine, "running", 5);
            Check("starts after a stop in the middle of a start", !done && (string)stopped["state"] == "stopped" && (string)now["state"] == "running", now);
            await engine.Stop();

            engine.Shell = "/no/shell";
            await engine.Start();
            now = await Until(engine, "running");
            Check("runs without a shell", (string)now["state"] == "running", now);
            Files.Signal(Pid(data), Files.SIGKILL);
            now = await Until(engine, "crashed", 5);
            await Task.Delay(500);
            Check("and says that it ended", (string)now["state"] == "crashed" && File.ReadAllLines(Path.Combine(data, "seedpipe.log")).Last().Contains(" ended: "), now);

            // The TV starts nothing from the app's folder, then nothing at all.
            var locked = Directory.CreateDirectory(Path.Combine(root, "bin")).FullName;
            foreach (var name in new[] { "seedpipe", "seedpipe-static" })
            {
                File.Copy(Path.Combine(package, "bin", name), Path.Combine(locked, name));
                Files.Mode(Path.Combine(locked, name), 0x1A4); // 0644
            }
            engine = Make(locked);
            var asked = engine.Report("");
            await engine.Start();
            await asked;
            now = await Until(engine, "running");
            Check("runs a copy when the app's folder is refused, a report or not", (string)now["state"] == "running" && File.ReadAllText(file).Contains(data + "/seedpipe\""), now);
            var before = Copies(root);
            var tested = await engine.Report("");
            Check("a report tests the running copy and leaves the others alone", before == Copies(root) && tested.Contains(data + "/seedpipe: ok"), Copies(root) + "\n" + tested);
            Check("stops the copy", (string)(await engine.Stop())["state"] == "stopped");
            foreach (var name in new[] { "seedpipe", "seedpipe-static" })
                File.WriteAllText(Path.Combine(locked, name), "not a program\u0001");
            var refusedAll = await engine.Start();
            Check("says why nothing runs", (string)refusedAll["state"] == "failed" && (string)refusedAll["error"] == "no-exec", refusedAll);
            Console.WriteLine(refusedAll.GetValueOrDefault("detail"));

            Directory.Delete(root, true);
            Console.WriteLine(failures == 0 ? "all good" : failures + " failed");
            return failures == 0 ? 0 : 1;
        }

        [DllImport("libc")]
        private static extern int waitpid(int pid, out int status, int options);

        // The app's main loop on the TV does this: it waits for every child, and
        // .NET's own Process then hangs, or ends the app.
        private static void TakeExitCodes()
        {
            new Thread(() => { while (true) if (waitpid(-1, out _, 0) < 0) Thread.Sleep(1); }) { IsBackground = true }.Start();
        }

        // The app's service, for the test to end as the TV does.
        private static async Task<int> Service(string[] args)
        {
            await new Engine(Path.Combine(args[0], "bin"), Path.Combine(args[0], "res"), args[1], new[] { args[2] }).Start();
            await Task.Delay(-1);
            return 0;
        }

        // Whether UPnP and NAT-PMP run, and which of them are greyed out in the web
        // console.
        private static async Task<string> Ports(string token)
        {
            using (var http = new HttpClient())
            {
                http.DefaultRequestHeaders.Add("X-Seedpipe-Token", token);
                var settings = JsonDocument.Parse(await http.GetStringAsync("http://127.0.0.1:7373/api/v1/settings")).RootElement;
                var running = settings.GetProperty("running");
                return running.GetProperty("upnp") + " " + running.GetProperty("natpmp") + " " +
                    string.Join(" ", settings.GetProperty("locked").EnumerateArray().Select(l => l.GetString()).Where(l => l == "upnp" || l == "natpmp"));
            }
        }

        // The server's copies, and the one that is remembered to find names.
        private static string Copies(string root)
        {
            return string.Join(" ", Directory.GetFiles(root, "seedpipe*", SearchOption.AllDirectories)
                .Where(f => !f.EndsWith(".log") && !f.StartsWith(Path.Combine(root, "bin"))).OrderBy(f => f)) +
                ", " + Files.Read(Path.Combine(root, "data", "finds-names"));
        }

        private static int Pid(string data)
        {
            return JsonSerializer.Deserialize<RunInfo>(File.ReadAllText(Path.Combine(data, "run.json"))).Pid;
        }
    }
}
