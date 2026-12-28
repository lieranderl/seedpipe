// Runs the seedpipe executable that comes with the app, without root: finds a
// place it may be started from, starts it, asks it over HTTP how it is, and
// stops it. No Tizen API here, so that it also runs on a computer (test/).
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;

namespace Seedpipe
{
    using Answer = Dictionary<string, object>;

    // What run.json keeps about the last start.
    internal sealed class RunInfo
    {
        public int Pid { get; set; }
        public string Boot { get; set; }
        public long At { get; set; }
        public string File { get; set; }
        public string Version { get; set; }
        public string Package { get; set; }
    }

    internal sealed class Engine
    {
        public const int ServerPort = 7373;
        private const string Alphabet = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
        private const int LogLimit = 1000000;
        // How long a start may take before a silent process counts as stuck.
        private const int StartSecs = 60;
        // The server's executables, best first. The first looks names up through
        // the TV's own C library, the second asks the name server itself.
        private static readonly string[] Programs = { "seedpipe", "seedpipe-static" };
        // A public tracker's web server, to see whether an executable looks names up.
        private const string Named = "http://tracker.opentrackr.org:1337";
        // Starts the server ($0 with the settings $1 and the log $2), puts its pid
        // into $3, waits, and logs how it ended: 137 is a kill, as when the TV needs
        // memory. This shell does so also after the TV has ended the service.
        // The TV does not end the server with the app it removes. The loop does,
        // once the settings are gone for longer than an update may take.
        private const string Launcher =
            "\"$0\" $4 serve --config \"$1\" &\n" +
            "server=$!\n" +
            "echo $server >\"$3\"\n" +
            "(\n" +
            "  missed=0\n" +
            "  while [ $missed -lt 6 ] && kill -0 $server && sleep 5; do\n" +
            "    if [ -e \"$1\" ]; then missed=0; else missed=$((missed + 1)); fi\n" +
            "  done\n" +
            "  [ $missed -lt 6 ] || { kill $server; sleep 15; kill -9 $server; }\n" +
            ") 2>/dev/null &\n" +
            "wait $server\n" +
            "code=$?\n" +
            "echo \"--- $(date -u +%Y-%m-%dT%H:%M:%SZ) ended: $code\"";
        private static readonly Regex Counters = new Regex("^seedpipe_(" + string.Join("|", new[] {
            "dht_nodes", "peers", "peers_discovered_total", "peer_dials_total", "inbound_connections_total",
            "magnet_resolutions_total", "torrents", "downloaded_bytes_total", "hash_failures_total",
            "stream_opens_total", "stream_served_bytes_total", "stream_failures_total", "stall_warnings_total",
            "stream_stall_failures_total", "stream_watchdog_escalations_total",
            "stream_first_byte_seconds_(sum|count)", "host_memory_available_bytes", "http_connections_refused_total"
        }) + ")[ {]");

        private readonly string binDir;
        private readonly string resourceDir;
        private readonly string[] otherDirs;
        private readonly HttpClient http = new HttpClient(new HttpClientHandler { UseProxy = false }) { Timeout = TimeSpan.FromSeconds(5) };
        private readonly object logLock = new object();
        private readonly Timer heartbeat;
        // One at a time looks for an executable: a start and a report would take
        // each other's copies away.
        private readonly SemaphoreSlim looking = new SemaphoreSlim(1, 1);
        // A start or a stop waits for the one before it to end.
        private readonly SemaphoreSlim turn = new SemaphoreSlim(1, 1);
        private volatile bool starting;
        private DateTime lastBeat = DateTime.UtcNow;

        public string DataDir { get; }
        // What else the report says: whether the TV loads the app's own library.
        public Func<string> Extra { get; set; }
        // Another one only for the test.
        public string Shell { get; set; } = "/bin/sh";

        public Engine(string binDir, string resourceDir, string dataDir, string[] otherDirs)
        {
            this.binDir = binDir;
            this.resourceDir = resourceDir;
            this.otherDirs = otherDirs.Where(d => !string.IsNullOrEmpty(d)).ToArray();
            DataDir = dataDir;
            Note("the app's service starts, package " + Package);
            // A gap says that the TV has paused the app.
            heartbeat = new Timer(_ => Beat(), null, 10000, 10000);
        }

        // --- Small helpers -----------------------------------------------------

        private string LogFile => Path.Combine(DataDir, "seedpipe.log");
        private string RunFile => Path.Combine(DataDir, "run.json");
        private string ConfigFile => Path.Combine(DataDir, "config.json");

        private void Beat()
        {
            var now = DateTime.UtcNow;
            var gap = (now - lastBeat).TotalSeconds;
            lastBeat = now;
            if (gap > 40) Note("the app's service was paused for about " + (int)gap + " s");
            TrimLog();
        }

        // Starts a long log over, with the old one beside it. A running server goes
        // on in the same file: it only ever appends.
        private void TrimLog()
        {
            lock (logLock)
            {
                try
                {
                    if (!File.Exists(LogFile) || new FileInfo(LogFile).Length <= LogLimit) return;
                    try { File.Copy(LogFile, LogFile + ".old", true); }
                    catch (IOException) { /* a full TV: better none than no room for the library */ }
                    using (var log = new FileStream(LogFile, FileMode.Open, FileAccess.Write, FileShare.ReadWrite)) log.SetLength(0);
                }
                catch (Exception e) when (e is IOException || e is UnauthorizedAccessException) { /* stays long */ }
            }
        }

        // A line of the service's own in the server's log.
        public void Note(string text)
        {
            lock (logLock)
            {
                try { File.AppendAllText(LogFile, "--- " + Now() + " " + text + "\n"); }
                catch (Exception e) when (e is IOException || e is UnauthorizedAccessException) { /* no log */ }
            }
        }

        private static string Now() => DateTime.UtcNow.ToString("yyyy-MM-ddTHH:mm:ssZ");

        public static string Random(int length)
        {
            var bytes = new byte[length];
            RandomNumberGenerator.Fill(bytes);
            return string.Concat(bytes.Select(b => Alphabet[b & 31]));
        }

        // A field of the package's build.json, or null.
        public string Build(string name)
        {
            var text = Files.Read(Path.Combine(resourceDir, "build.json"));
            if (text == null) return null;
            using (var json = JsonDocument.Parse(text))
                return json.RootElement.TryGetProperty(name, out var value) ? value.ToString() : null;
        }

        private string Package => Build("version") + " (" + Build("build") + ")"; // as `seedpipe --version` has it

        // Differs after every start of the TV: a pid from before it means nothing.
        private static string BootId() => (Files.Read("/proc/sys/kernel/random/boot_id") ?? "").Trim();

        private Dictionary<string, string> Variables()
        {
            var all = Environment.GetEnvironmentVariables();
            var variables = all.Keys.Cast<string>().ToDictionary(name => name, name => (string)all[name]);
            variables["PATH"] = "/usr/bin:/bin:/usr/sbin:/sbin";
            variables["HOME"] = variables["TMPDIR"] = DataDir;
            // The TV's root certificates may be outdated, or out of the app's reach.
            variables["SSL_CERT_FILE"] = Path.Combine(resourceDir, "cacert.pem");
            // Minutes between saves of a film's position. The TV may kill the server
            // as it goes off, so more often than every 15. Not in the settings' file:
            // an app that is there already keeps its old one.
            variables["SEEDPIPE_SAVE_EVERY"] = "5";
            return variables;
        }

        private Task<Spawn.Result> Run(int millis, string file, params string[] arguments)
        {
            return Spawn.Run(millis, file, arguments, Variables());
        }

        private static string Exit(int code) => code == Spawn.Unknown ? "?" : code.ToString();

        // --- The executable ------------------------------------------------------

        private sealed class Found
        {
            public string File;
            public string Version;
            public int Grade;
        }

        // Whether the server in `file` looks names up on this TV: 2 when it does, 1
        // when it seems to, 0 when not. Its client asks for a page, and an answer or
        // a refused connection means that it found the name.
        private async Task<(int, string)> TryNames(string file)
        {
            var result = await Run(8000, file, "status", "--server", Named);
            var said = Regex.Replace(result.Said.Split('\n')[0], @"^\w+: (cannot reach .*? at \S+: )?", "");
            if (said.Length > 200) said = said.Substring(0, 200);
            if (result.Problem != null) return (0, result.Problem);
            if (result.Code == 0 || Regex.IsMatch(said, @"^\d{3} |tcp connect error")) return (2, "ok");
            if (result.Code > 128 || said == "" || said.Contains("dns error")) return (0, said == "" ? "exit " + Exit(result.Code) : said);
            return (1, "seem ok, " + said);
        }

        private static string Copy(string from, string to)
        {
            try
            {
                var there = new FileInfo(to);
                if (!there.Exists || there.Length != new FileInfo(from).Length ||
                    !Digest(from).SequenceEqual(Digest(to)))
                {
                    lock (Spawn.Starting) File.Copy(from, to + ".new", true);
                    File.Move(to + ".new", to, true);
                }
                return Files.Mode(to, 0x1ED); // 0755
            }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException)
            {
                Files.Remove(to + ".new"); // half a copy would fill the folder
                return e.Message;
            }
        }

        private static byte[] Digest(string file)
        {
            using (var hash = SHA256.Create())
            using (var stream = File.OpenRead(file))
                return hash.ComputeHash(stream);
        }

        // An executable that runs, where the TV lets it: in the app's own folder,
        // else a copy in another. Of two that run, the one that looks names up; when
        // neither does, as without a network, the one that did before, else the
        // first. Null when none runs. With `all`, for the report, both are tried, and
        // nothing changes for the next start. A copy writes 28 MB to the TV's storage,
        // so also the report makes one only where the app's own folder doesn't do.
        private async Task<Found> Executable(List<string> tried, bool all)
        {
            var memory = Path.Combine(DataDir, "finds-names");
            var before = Files.Read(memory);
            var shipped = Programs.OrderBy(p => p == before ? 0 : 1)
                .Select(p => Path.Combine(binDir, p)).Where(File.Exists).ToArray();
            if (shipped.Length == 0) tried.Add(binDir + ": no server in the package");
            var run = ReadRun();
            var running = Alive(run) ? run.File : null; // can't be replaced, and stays
            void Drop(string file) // copies are large
            {
                if (Path.GetDirectoryName(file) != binDir && file != running) Files.Remove(file);
            }
            Found best = null;
            foreach (var dir in new[] { binDir, DataDir }.Concat(otherDirs))
            {
                foreach (var from in shipped)
                {
                    var file = Path.Combine(dir, Path.GetFileName(from));
                    if (dir != binDir && file != running)
                    {
                        var problem = Copy(from, file);
                        if (problem != null) { tried.Add(file + ": copy " + problem); Drop(file); continue; }
                    }
                    var result = await Run(20000, file, "--version");
                    var version = Regex.Match(result.Said, @"^seedpipe \d.*", RegexOptions.Multiline).Value;
                    if (result.Problem != null || version == "")
                    {
                        tried.Add(file + ": " + (result.Problem ?? "exit " + Exit(result.Code) + " " + result.Said));
                        Drop(file);
                        continue;
                    }
                    var clock = Stopwatch.StartNew();
                    var (grade, words) = await TryNames(file);
                    tried.Add(file + ": ok, names " + words + ", " + clock.ElapsedMilliseconds + " ms");
                    if (best == null || grade > best.Grade)
                    {
                        if (best != null) Drop(best.File);
                        best = new Found { File = file, Version = version, Grade = grade };
                        if (all) Drop(file);
                    }
                    else Drop(file);
                    if (grade == 2 && !all) break;
                }
                if (best != null) break;
            }
            if (!all && best != null && best.Grade > 0 && Path.GetFileName(best.File) != before)
            {
                try { File.WriteAllText(memory, Path.GetFileName(best.File)); }
                catch (IOException) { /* it is asked again next time */ }
            }
            return best;
        }

        private string Setting(string name)
        {
            try
            {
                using (var json = JsonDocument.Parse(Files.Read(ConfigFile) ?? "{}"))
                    return json.RootElement.TryGetProperty(name, out var value) ? value.ToString() : null;
            }
            catch (JsonException) { return null; }
        }

        // Up to 1.7.0 these settings turned UPnP and NAT-PMP off. What they say is
        // fixed in the web console, so an update takes it out: both are then on, as
        // on Android TV, and can be switched off there.
        private void Unlock()
        {
            if (Setting("no_upnp") == null && Setting("no_natpmp") == null) return;
            try
            {
                var settings = JsonSerializer.Deserialize<Answer>(Files.Read(ConfigFile));
                settings.Remove("no_upnp");
                settings.Remove("no_natpmp");
                WriteSettings(settings);
            }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException)
            {
                Files.Remove(ConfigFile + ".new"); // the old settings do as well, until the next start
            }
        }

        private void WriteSettings(Answer settings)
        {
            Files.WritePrivate(ConfigFile, JsonSerializer.Serialize(settings, new JsonSerializerOptions { WriteIndented = true }) + "\n");
        }

        // The server's settings, made at the first start and kept after that.
        private string Token(bool create)
        {
            var known = Setting("token");
            if (known != null && create) Unlock();
            if (known != null || !create) return known;
            var random = Random(8);
            var token = random.Substring(0, 4) + "-" + random.Substring(4);
            WriteSettings(new Answer
            {
                ["listen"] = "0.0.0.0:" + ServerPort,
                ["lan_control"] = true,
                ["web_ui"] = true,
                ["token"] = token,
                // Lampa's page on the TV has an origin of its own.
                ["cors_origins"] = new[] { "*" },
                ["state_dir"] = Path.Combine(DataDir, "state"),
                ["profile"] = "tv",
                ["cache_burst"] = "off",
                // The server refuses DLNA to its own device, so it is no use to this
                // TV, and it shows the library to the whole network without a token.
                ["dlna"] = false
            });
            return token;
        }

        // --- The running server --------------------------------------------------

        private async Task<(string problem, int code, string body)> Call(string method, string target, string token)
        {
            using (var request = new HttpRequestMessage(new HttpMethod(method), "http://127.0.0.1:" + ServerPort + target))
            {
                if (!string.IsNullOrEmpty(token)) request.Headers.TryAddWithoutValidation("X-Seedpipe-Token", token);
                if (method == "POST") request.Content = new ByteArrayContent(Array.Empty<byte>());
                try
                {
                    using (var response = await http.SendAsync(request))
                        return (null, (int)response.StatusCode, await response.Content.ReadAsStringAsync());
                }
                catch (OperationCanceledException) { return ("no answer", 0, null); }
                catch (HttpRequestException e) { return (e.InnerException is SocketException s ? s.SocketErrorCode.ToString() : e.Message, 0, null); }
                catch (IOException e) { return (e.Message, 0, null); }
            }
        }

        private RunInfo ReadRun()
        {
            var text = Files.Read(RunFile);
            if (text == null) return null;
            try { return JsonSerializer.Deserialize<RunInfo>(text); }
            catch (JsonException) { return null; }
        }

        private static bool Alive(RunInfo run)
        {
            if (run == null || run.Pid <= 0 || run.Boot != BootId()) return false;
            var command = Files.Read("/proc/" + run.Pid + "/cmdline");
            // An ended process that nobody has waited for has an empty one. One that
            // the app may not read is another program with the server's old pid.
            return command != null && command.Contains("seedpipe") && command.Contains("config.json");
        }

        // A server that an app removed since had started with the same settings
        // file, and that this one may stop. It knows another token.
        private RunInfo Leftover()
        {
            try
            {
                foreach (var process in Directory.GetDirectories("/proc"))
                    if (int.TryParse(Path.GetFileName(process), out var pid) &&
                        (Files.Read(process + "/cmdline") ?? "").EndsWith("\0serve\0--config\0" + ConfigFile + "\0") && Files.Signal(pid, 0))
                        return new RunInfo { Pid = pid, Boot = BootId() };
            }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException) { /* not for this app to see */ }
            return null;
        }

        // Its process group and session: the TV ends an app by its group.
        private static string Group(string pid)
        {
            var stat = Files.Read("/proc/" + pid + "/stat") ?? "";
            var fields = stat.Substring(stat.LastIndexOf(')') + 1).Trim().Split(' ');
            return fields.Length > 3 ? "group " + fields[2] + ", session " + fields[3] : "group ?";
        }

        private static string FirstLine(string file, string name)
        {
            var match = Regex.Match(Files.Read(file) ?? "", "^" + name + @"\s*:\s*(.*)$", RegexOptions.Multiline);
            return match.Success ? match.Groups[1].Value.Trim() : "?";
        }

        // The TV's addresses in the home network. First the one that leads out of it:
        // the QR code opens that one, and a cable without a network has one too.
        private static List<string> LanAddresses()
        {
            var route = ByRoute();
            try
            {
                return NetworkInterface.GetAllNetworkInterfaces()
                    .SelectMany(i => i.GetIPProperties().UnicastAddresses)
                    .Select(a => a.Address)
                    .Where(a => a.AddressFamily == AddressFamily.InterNetwork && !IPAddress.IsLoopback(a))
                    .Select(a => a.ToString()).OrderBy(a => route.Contains(a) ? 0 : 1).ToList();
            }
            catch (Exception e) when (e is NetworkInformationException || e is PlatformNotSupportedException || e is IOException)
            {
                return route;
            }
        }

        // The address the TV would send from. All there is when it lists no interfaces
        // to the app.
        private static List<string> ByRoute()
        {
            try
            {
                using (var socket = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp))
                {
                    socket.Connect(new IPEndPoint(IPAddress.Parse("192.0.2.1"), 9)); // sends nothing
                    return new List<string> { ((IPEndPoint)socket.LocalEndPoint).Address.ToString() };
                }
            }
            catch (SocketException) { return new List<string>(); }
        }

        // The log's last lines, without what is nobody else's business: people post
        // photos of them. A line that came back, but for its time and its stream (a
        // player that tries again is a new one), is there once, where it was last,
        // with how many times.
        private string LogTail(int lines, string token)
        {
            var text = Files.Read(LogFile) ?? "";
            if (!string.IsNullOrEmpty(token)) text = text.Replace(token, "XXXX-XXXX");
            var order = new List<string>();
            var seen = new Dictionary<string, (string line, int times)>();
            foreach (var line in text.Trim().Split('\n').Reverse())
            {
                var same = Regex.Replace(Regex.Replace(line, @"^\d{4}-\S+Z\s+", ""), @" retry_in=\S+| stream=\d+", "");
                if (seen.TryGetValue(same, out var entry)) seen[same] = (entry.line, entry.times + 1);
                else if (order.Count < lines) { seen[same] = (line, 1); order.Add(same); }
            }
            order.Reverse();
            return Anonymous(string.Join("\n", order.Select(k => (seen[k].times > 1 ? "(" + seen[k].times + " times) " : "") + seen[k].line)));
        }

        // `state` is stopped, starting, running, stuck (its process does not
        // answer), crashed (it went away by itself) or foreign (another server has
        // the port).
        public async Task<Answer> Status()
        {
            var answer = await Look();
            var state = (string)answer["state"];
            if (starting && (state == "stopped" || state == "crashed")) answer["state"] = "starting";
            return answer;
        }

        // The same, blind to a start that is still looking for an executable.
        private async Task<Answer> Look()
        {
            var token = Token(false);
            var run = ReadRun();
            var (problem, code, body) = await Call("GET", "/api/v1/status", token);
            var answer = new Answer { ["port"] = ServerPort };
            if (problem == null && code == 200 && token != null)
            {
                answer["state"] = "running";
                answer["token"] = token;
                answer["lan"] = LanAddresses();
                answer["memory"] = Alive(run) ? FirstLine("/proc/" + run.Pid + "/status", "VmRSS") : "?";
                answer["server"] = Parse(body);
                // Started by another package: the app was updated since.
                answer["outdated"] = run != null && run.Package != Package;
                var (noAnswer, requestsCode, requests) = await Call("GET", "/api/v1/access/requests", token);
                answer["requests"] = noAnswer == null && requestsCode == 200 ? Parse(requests) : Array.Empty<object>();
                return answer;
            }
            if (problem == null)
            {
                var leftover = code == 401 && Leftover() != null;
                answer["state"] = leftover ? "stopped" : "foreign";
                answer["outdated"] = leftover; // a start ends it first
            }
            else if (Alive(run))
            {
                var age = DateTimeOffset.UtcNow.ToUnixTimeSeconds() - run.At;
                answer["state"] = age >= 0 && age < StartSecs ? "starting" : "stuck";
            }
            else if (run != null && run.Boot == BootId())
            {
                answer["state"] = "crashed";
                answer["log"] = LogTail(3, token);
            }
            else
            {
                answer["state"] = "stopped";
            }
            return answer;
        }

        private static object Parse(string body)
        {
            try { return JsonDocument.Parse(body).RootElement.Clone(); }
            catch (JsonException) { return null; }
        }

        private static Answer Failed(string error, string detail)
        {
            return new Answer { ["state"] = "failed", ["error"] = error, ["detail"] = detail };
        }

        public async Task<Answer> Start()
        {
            lock (logLock)
            {
                if (starting) return new Answer { ["state"] = "starting" };
                starting = true;
            }
            await turn.WaitAsync();
            try
            {
                var now = await Look();
                var state = (string)now["state"];
                var end = now.TryGetValue("outdated", out var old) && (bool)old;
                // One that hangs has told nobody its token.
                if (!end && (state == "stopped" || state == "crashed")) end = Leftover() != null;
                if (end)
                {
                    now = await End();
                    if ((string)now["state"] != "stopped") return now;
                    state = "stopped";
                }
                if (state != "stopped" && state != "crashed") return now;
                await looking.WaitAsync();
                try
                {
                    var tried = new List<string>();
                    var found = await Executable(tried, false);
                    if (found != null) return await Launch(found, state == "crashed");
                    Note("no server runs here:\n" + string.Join("\n", tried));
                    return Failed("no-exec", string.Join("\n", tried));
                }
                finally { looking.Release(); }
            }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException || e is InvalidOperationException)
            {
                return Failed("launch", e.Message);
            }
            finally
            {
                starting = false;
                turn.Release();
            }
        }

        private async Task<Answer> Launch(Found found, bool crashed)
        {
            var token = Token(true);
            Directory.CreateDirectory(Path.Combine(DataDir, "state"));
            TrimLog();
            if (crashed) Note("the server had gone away by itself");
            Note("start: " + found.Version + ", " + found.File);

            // A TV may keep the shell from the app. The server then runs without one,
            // and only this service can say how it ended.
            var shell = (await Run(5000, Shell, "-c", "echo yes")).Said == "yes";
            // For a developer the log also has what each player asks for, as after a
            // seek. That names the torrents, so not for others.
            var more = string.IsNullOrEmpty(Build("key")) ? "" : "-v";
            var pidFile = Path.Combine(DataDir, "server.pid");
            Files.Remove(pidFile);
            var (pid, error) = shell
                ? Spawn.Start(Shell, new[] { "-c", Launcher, found.File, ConfigFile, LogFile, pidFile, more }, Variables(), LogFile)
                : Spawn.Start(found.File, new[] { more, "serve", "--config", ConfigFile }.Where(a => a != "").ToArray(), Variables(), LogFile);
            if (error != 0) return Failed("launch", "errno " + error);
            var end = Spawn.End(pid);
            if (shell)
            {
                var group = pid;
                pid = 0;
                for (var i = 0; i < 100 && pid == 0; i++)
                {
                    var said = Files.Read(pidFile);
                    if (said != null && said.EndsWith("\n")) int.TryParse(said, out pid);
                    else await Task.Delay(50);
                }
                Files.Remove(pidFile);
                if (pid == 0)
                {
                    Files.Signal(-group, Files.SIGKILL);
                    return Failed("launch", "no pid\n" + LogTail(4, token));
                }
            }
            else
            {
                Note("started without a shell");
                _ = end.ContinueWith(e => Note("ended: " + Exit(e.Result)));
            }
            var run = new RunInfo
            {
                Pid = pid,
                Boot = BootId(),
                At = DateTimeOffset.UtcNow.ToUnixTimeSeconds(),
                File = found.File,
                Version = found.Version,
                Package = Package
            };
            Files.WritePrivate(RunFile, JsonSerializer.Serialize(run) + "\n");
            // Long enough to see a refused option or a taken port.
            await Task.Delay(1500);
            if (Alive(run)) return new Answer { ["state"] = "starting", ["crashed"] = crashed };
            Files.Remove(RunFile);
            return Failed("launch", LogTail(4, token));
        }

        public async Task<Answer> Stop()
        {
            await turn.WaitAsync();
            try { return await End(); }
            finally { turn.Release(); }
        }

        private async Task<Answer> End()
        {
            var token = Token(false);
            var run = ReadRun();
            if (!Alive(run)) run = Leftover();
            var clock = Stopwatch.StartNew();
            var killed = false;
            var (problem, code, _) = await Call("POST", "/api/v1/shutdown", token);
            if (problem == null && code != 202 && !Alive(run)) return new Answer { ["state"] = "foreign", ["error"] = "foreign" };
            if ((problem != null || code != 202) && Alive(run)) Files.Signal(run.Pid, Files.SIGTERM);
            while (true)
            {
                (problem, _, _) = await Call("GET", "/healthz", "");
                if (problem != null && problem != "no answer" && !Alive(run))
                {
                    Files.Remove(RunFile);
                    return new Answer { ["state"] = "stopped" };
                }
                // The server may take 5 seconds to stop, and the app waits 40.
                if (clock.Elapsed.TotalSeconds > 25) return new Answer { ["state"] = "stuck", ["error"] = "stop" };
                if (clock.Elapsed.TotalSeconds > 15 && !killed)
                {
                    killed = true;
                    if (Alive(run)) Files.Signal(run.Pid, Files.SIGKILL);
                }
                await Task.Delay(500);
            }
        }

        // Let the app with this access request in, or refuse it.
        public async Task<Answer> Answer(string id, bool allow)
        {
            var target = "/api/v1/access/requests/" + Uri.EscapeDataString(id);
            var (problem, code, _) = await Call(allow ? "POST" : "DELETE", allow ? target + "/allow" : target, Token(false));
            if (problem == null && code == 204) return new Answer();
            Note("the access request was not answered: " + (problem ?? "HTTP " + code));
            return new Answer { ["error"] = problem ?? "HTTP " + code };
        }

        // What signs one phone in to the web console: a code that works once and for
        // 5 minutes, and a QR code that opens the console with it. The token is in
        // neither. Without a home network or a console there is nothing to open.
        public async Task<Answer> Pair()
        {
            var address = LanAddresses().FirstOrDefault();
            if (address == null || Setting("web_ui") != "True") return new Answer();
            var (problem, status, body) = await Call("POST", "/api/v1/pairing", Token(false));
            if (problem != null || status != 201 || !(Parse(body) is JsonElement json) || !json.TryGetProperty("code", out var code))
            {
                Note("no pairing code: " + (problem ?? "HTTP " + status));
                return new Answer();
            }
            var url = "http://" + address + ":" + ServerPort + "/ui#code=" + code.GetString();
            return new Answer { ["code"] = code.GetString(), ["url"] = url, ["qr"] = Qr.Encode(url) };
        }

        // --- The report ------------------------------------------------------------

        // The report may go to a public forum: take out what tells the torrents and
        // every address that is not of a home network.
        private static string Anonymous(string text)
        {
            text = Regex.Replace(text, @"\btorrent=.*?(?= [a-z_]+=|$)", "torrent=…", RegexOptions.Multiline);
            text = Regex.Replace(text, @"\b[0-9a-f]{40}\b", "…", RegexOptions.IgnoreCase);
            text = Regex.Replace(text, @"\b\d{1,3}(\.\d{1,3}){3}\b", m =>
                Regex.IsMatch(m.Value, @"^(0|10|127|169\.254|192\.168|172\.(1[6-9]|2\d|3[01]))\.") ? m.Value : "x.x.x.x");
            return Regex.Replace(text, @"\b[0-9a-f]{1,4}(:[0-9a-f]{0,4}){3,7}", "x:x", RegexOptions.IgnoreCase);
        }

        private static string[] List(string dir, string pattern)
        {
            try { return Directory.GetFiles(dir, pattern).Select(Path.GetFileName).ToArray(); }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException) { return new[] { e.GetType().Name }; }
        }

        // What there is to know about this TV and the server.
        public async Task<string> Report(string screen)
        {
            var token = Token(false);
            var tried = new List<string>();
            var now = await Status();
            Found found;
            await looking.WaitAsync();
            try { found = await Executable(tried, true); }
            finally { looking.Release(); }
            var shell = await Run(5000, Shell, "-c", "id; uname -mr");
            var net = await NetCheck.Run();
            var (noMetrics, metricsCode, metrics) = await Call("GET", "/metrics", token);
            var run = ReadRun();
            var text = new StringBuilder();
            void Add(string title, string value) { text.Append(title).Append(": ").Append(value).Append('\n'); }
            string Indented(IEnumerable<string> lines) => string.Concat(lines.Select(l => "\n  " + l));

            Add("Seedpipe", (found?.Version ?? "does not run") + ", Tizen package " + Package);
            Add("Screen", screen == "" ? "not asked by the screen's app" : screen);
            Add("System", RuntimeInformation.OSDescription + " " + RuntimeInformation.ProcessArchitecture + ", " + RuntimeInformation.FrameworkDescription);
            Add("Shell", shell.Problem ?? shell.Said.Replace('\n', ' '));
            Add("Exit codes", Spawn.Taken + " of " + Spawn.Ended + " taken by the app's main loop");
            Add("Security", "label " + (Files.Read("/proc/self/attr/current") ?? "?").Trim('\0', '\n', ' ') +
                ", capabilities " + FirstLine("/proc/self/status", "CapEff") + ", seccomp " + FirstLine("/proc/self/status", "Seccomp") +
                ", no new privileges " + FirstLine("/proc/self/status", "NoNewPrivs"));
            // "127.0.0.1/32 -CIPSO" keeps other apps, such as Lampa, from the server there.
            Add("Network labels", (Files.Read("/sys/fs/smackfs/netlabel") ?? "not readable").Trim().Replace("\n", "; "));
            Add("Groups", Indented((Files.Read("/proc/self/cgroup") ?? "?").Trim().Split('\n')));
            Add("CPU", FirstLine("/proc/cpuinfo", "(?:model name|Processor)") + " x" + Environment.ProcessorCount + ", " + FirstLine("/proc/cpuinfo", "Features"));
            Add("RAM", FirstLine("/proc/meminfo", "MemTotal") + ", available " + FirstLine("/proc/meminfo", "MemAvailable") +
                ", swap " + FirstLine("/proc/meminfo", "SwapTotal"));
            Add("Folders", Indented(new[] { "package " + binDir, "data " + DataDir }.Concat(otherDirs)));
            Add("Mounts", Indented((Files.Read("/proc/mounts") ?? "").Split('\n')
                .Where(l => Regex.IsMatch(l, @" /(opt|tmp|usr|home)?(/\S*)? ") && !l.Contains("/proc")).Take(40)));
            Add("Runs from", Indented(tried));
            Add("Own library", Extra == null ? "not tried" : Extra());
            Add("Libraries", string.Join(", ", List("/lib", "ld-*").Concat(List("/lib", "libc-*"))));
            var resolv = Files.Read("/etc/resolv.conf");
            Add("Network", Anonymous("address " + string.Join(", ", LanAddresses()) + ", resolv.conf " +
                (resolv == null ? "missing" : string.Join(", ", resolv.Split('\n').Where(l => l.StartsWith("nameserver"))) ) + Indented(net)));
            Add("State", (string)now["state"]);
            if (Alive(run))
            {
                var proc = "/proc/" + run.Pid + "/";
                Add("Process", "package " + run.Package + ", " + run.File + ", memory " + FirstLine(proc + "status", "VmRSS") +
                    ", most " + FirstLine(proc + "status", "VmHWM") + ", oom " + (Files.Read(proc + "oom_score_adj") ?? "?").Trim() +
                    ", up " + (DateTimeOffset.UtcNow.ToUnixTimeSeconds() - run.At) + " s, pid " + run.Pid + ", " + Group(run.Pid.ToString()));
            }
            Add("Service", "memory " + FirstLine("/proc/self/status", "VmRSS") + ", oom " + (Files.Read("/proc/self/oom_score_adj") ?? "?").Trim() +
                ", up " + (int)(DateTime.Now - System.Diagnostics.Process.GetCurrentProcess().StartTime).TotalSeconds + " s, " + Group("self"));
            if (now.TryGetValue("server", out var server) && server != null)
            {
                Add("Server", Anonymous(JsonSerializer.Serialize(server)));
                Add("Counters", noMetrics ?? string.Join("; ", metrics.Split('\n')
                    .Where(l => Counters.IsMatch(l) && !Regex.IsMatch(l, @" 0(\.0*)?$")).Select(l => l.Replace("seedpipe_", ""))));
            }
            Add("Log", "\n" + LogTail(100, token));
            var all = text.ToString();
            return string.IsNullOrEmpty(token) ? all : all.Replace(token, "XXXX-XXXX");
        }
    }
}
