// The app on the screen: starts the server when opened, shows how it is and
// where to reach it, and answers Lampa's request for access.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading.Tasks;
using Tizen.Applications;
using Tizen.NUI;
using Tizen.NUI.BaseComponents;

namespace Seedpipe
{
    internal sealed class Program : NUIApplication
    {
        private const string Service = "io.seedpipe.tizen.service";
        public static readonly Color Ground = new Color(0.098f, 0.118f, 0.141f, 1);
        public static readonly Color Bright = new Color(0.945f, 0.953f, 0.961f, 1);
        public static readonly Color Dim = new Color(0.702f, 0.737f, 0.773f, 1);
        public static readonly Color Idle = new Color(0.227f, 0.267f, 0.310f, 1);
        public static readonly Color Selected = new Color(0.333f, 0.376f, 0.424f, 1);
        public static readonly Color Focused = new Color(0.859f, 0.251f, 0.145f, 1);

        private ServiceClient service;
        private View screen; // how the server is
        private Support support; // the ways to donate in its place, or null
        private TextLabel state;
        private TextLabel note;
        private TextLabel hint;
        private readonly List<TextLabel> facts = new List<TextLabel>();
        private readonly List<(TextLabel view, Action press)> buttons = new List<(TextLabel, Action)>();
        private string shown = ""; // which buttons, and for which access request
        private int focus; // -1: none yet
        private DateTime changed; // when the buttons did
        private Timer timer;
        private bool busy; // a start or stop is under way
        private bool asking; // a status is
        private bool wanted = true; // until the Stop button
        private bool fresh = true; // just opened: start the server if it does not run
        private int silent; // how often the service has not answered
        private string refusal = ""; // why the TV did not start the service
        private string last = "";
        private JsonElement? latest; // what the service said then
        private string request = ""; // the access request on the screen
        private readonly List<TextLabel> phone = new List<TextLabel>(); // what is under the QR code
        private QrSquare square; // with that code
        private JsonElement? pair; // a one-time code for a phone, and its QR code
        private double paired = double.NegativeInfinity; // when it was asked for, by `clock`
        private bool pairing; // it is being asked for
        private bool unpaired; // there was none to be had
        private readonly Stopwatch clock = Stopwatch.StartNew();
        private bool visible = true;

        protected override void OnCreate()
        {
            base.OnCreate();
            service = new ServiceClient(DirectoryInfo.Data);
            var window = Window.Instance;
            window.BackgroundColor = Ground;
            window.KeyEvent += OnKey;
            screen = new View { Size2D = new Size2D(1920, 1080) };
            window.GetDefaultLayer().Add(screen);

            Add(Label(120, 60, 1680, 80, 56, Bright), "Seedpipe " + Release());
            state = Label(120, 170, 1680, 70, 48, Bright);
            note = Label(120, 245, 1680, 480, 28, Dim);
            hint = Label(120, 960, 1680, 80, 28, Dim);
            foreach (var label in new[] { state, note, hint }) Add(label, "");
            for (var i = 0; i < 4; i++)
            {
                facts.Add(Label(120, 270 + i * 130, 1180, 45, 28, Dim));
                facts.Add(Label(120, 312 + i * 130, 1180, 60, 38, Bright));
            }
            foreach (var fact in facts) Add(fact, "");
            foreach (var (y, height, size, color) in new[] { (600, 76, 28, Dim), (680, 60, 44, Bright), (742, 100, 24, Dim) })
            {
                var label = Label(1340, y, 460, height, size, color);
                label.HorizontalAlignment = HorizontalAlignment.Center;
                phone.Add(label);
                Add(label, "");
            }
            square = new QrSquare(screen, 1570, 170, 10);
            Show("checking", null);

            LaunchService();
            timer = new Timer(2000);
            timer.Tick += (_, __) => { _ = Poll(); return true; };
            timer.Start();
        }

        protected override void OnResume()
        {
            base.OnResume();
            // The app can outlive the server: the TV may keep it over a night off.
            fresh = wanted;
            visible = true;
            paired = double.NegativeInfinity;
            _ = Poll();
        }

        protected override void OnPause()
        {
            visible = false;
            CloseSupport(); // the app opens on how the server is
            // Its code may have expired when the app comes back.
            pair = null;
            if (last == "running") Show(last, latest);
            base.OnPause();
        }

        // On the screen, since a photo of it is what people send with a problem.
        private string Release()
        {
            try
            {
                using (var json = JsonDocument.Parse(File.ReadAllText(System.IO.Path.Combine(DirectoryInfo.Resource, "build.json"))))
                    return json.RootElement.GetProperty("version").GetString();
            }
            catch (Exception e) when (e is IOException || e is UnauthorizedAccessException || e is JsonException || e is KeyNotFoundException) { return "?"; }
        }

        private void LaunchService()
        {
            try
            {
                AppControl.SendLaunchRequest(new AppControl { ApplicationId = Service, Operation = AppControlOperations.Default });
                refusal = "";
            }
            catch (Exception e)
            {
                refusal = e.GetType().Name + ": " + e.Message;
            }
        }

        // --- The screen --------------------------------------------------------

        public static TextLabel Label(int x, int y, int width, int height, int size, Color color)
        {
            return new TextLabel
            {
                Position2D = new Position2D(x, y),
                Size2D = new Size2D(width, height),
                PixelSize = size,
                TextColor = color,
                MultiLine = true,
                Ellipsis = true
            };
        }

        private void Add(TextLabel label, string text)
        {
            label.Text = text;
            screen.Add(label);
        }

        private static string String(JsonElement? answer, string name)
        {
            return answer is JsonElement json && json.ValueKind == JsonValueKind.Object && json.TryGetProperty(name, out var value)
                ? value.ToString() : "";
        }

        // Focuses the button `first`, or none: OK pressed once too often must not
        // stop the server.
        private void SetButtons(int first, params (string text, Action press)[] wantedButtons)
        {
            var same = request + "|" + string.Join("|", wantedButtons.Select(b => b.text));
            if (same == shown) return;
            shown = same;
            changed = DateTime.UtcNow;
            foreach (var (view, _) in buttons)
            {
                screen.Remove(view);
                view.Dispose();
            }
            buttons.Clear();
            foreach (var (text, press) in wantedButtons)
            {
                var button = Label(120 + buttons.Count * 460, 850, 420, 84, 34, Bright);
                button.HorizontalAlignment = HorizontalAlignment.Center;
                button.VerticalAlignment = VerticalAlignment.Center;
                Add(button, text);
                buttons.Add((button, press));
            }
            focus = first;
            Paint();
        }

        private void Paint()
        {
            for (var i = 0; i < buttons.Count; i++) buttons[i].view.BackgroundColor = i == focus ? Focused : Idle;
        }

        private void Show(string name, JsonElement? answer)
        {
            last = name;
            latest = answer;
            var running = name == "running";
            if (!running)
            {
                // A server that starts again does not know the code.
                pair = null;
                paired = double.NegativeInfinity;
                unpaired = false;
            }
            state.Text = Text.Of(name);
            var details = new List<string>();
            if (name == "failed") details.Add(Text.Of(String(answer, "error")));
            if (name == "crashed") details.Add(Text.Of("crashedNote"));
            if (name == "foreign") details.Add(Text.Of("foreignNote"));
            if (name == "service") details.Add(refusal != "" ? refusal : service.Problem);
            details.Add(String(answer, "detail"));
            details.Add(String(answer, "log"));
            note.Text = string.Join("\n", details.Where(d => d != ""));

            var asks = running && answer is JsonElement json && json.TryGetProperty("requests", out var list) &&
                list.ValueKind == JsonValueKind.Array && list.GetArrayLength() > 0 ? list[0] : (JsonElement?)null;
            request = String(asks, "id");
            var addresses = Addresses(answer);
            if (asks != null)
            {
                CloseSupport(); // Lampa does not wait long for an answer
                // An app on this TV comes from the TV's network address.
                var from = String(asks, "address");
                if (String(asks, "local") == "True" || addresses.Contains(from)) from = Text.Of("thisTv");
                note.Text = string.Format(Text.Of("ask"), String(asks, "name"),
                    string.Join(", ", new[] { from, String(asks, "origin") }.Where(p => p != "")), String(asks, "code"));
            }
            var offers = running && asks == null && String(pair, "qr") != "";

            var lines = new string[8];
            if (running && asks == null)
            {
                var lan = addresses.Select(a => "http://" + a + ":7373").ToList();
                // Not 127.0.0.1: there the TV lets an app reach only itself.
                lines = new[]
                {
                    Text.Of("lampa"), lan.Count == 0 ? Text.Of("noNetwork") : lan[0] + "/seedpipe.js",
                    Text.Of("console"), lan.Count == 0 ? Text.Of("noNetwork") : string.Join("   ", lan.Select(a => a + "/ui")),
                    Text.Of("memory"), Megabytes(String(answer, "memory")),
                    // People post photos of this screen: only when no code could be made.
                    unpaired ? Text.Of("token") : "", unpaired ? String(answer, "token") : ""
                };
            }
            for (var i = 0; i < facts.Count; i++) facts[i].Text = lines[i] ?? "";
            hint.Text = running ? Text.Of("hint") : "";

            square.Draw(offers ? String(pair, "url") : "", offers ? pair.Value.GetProperty("qr").EnumerateArray().Select(r => r.GetString()).ToArray() : null);
            phone[0].Text = offers ? Text.Of("scan") : "";
            phone[1].Text = offers ? String(pair, "code") : "";
            phone[2].Text = offers ? Text.Of("once") : "";

            var id = request;
            (string, Action) donate = (Text.Of("support"), OpenSupport);
            if (asks != null) SetButtons(0, (Text.Of("deny"), () => _ = Decide(id, false)), (Text.Of("allow"), () => _ = Decide(id, true)));
            else if (offers) SetButtons(1, (Text.Of("stop"), () => _ = Stop()), (Text.Of("newCode"), () => { paired = double.NegativeInfinity; _ = Poll(); }), donate);
            else if (running || name == "stuck") SetButtons(-1, (Text.Of("stop"), () => _ = Stop()), donate);
            else if (name == "stopped" || name == "crashed" || name == "failed" || name == "service") SetButtons(0, (Text.Of("start"), () => _ = Start()), donate);
            else SetButtons(0);
        }

        private void OpenSupport()
        {
            screen.Hide();
            support = new Support();
        }

        private void CloseSupport()
        {
            if (support == null) return;
            support.Close();
            support = null;
            screen.Show();
        }

        private static List<string> Addresses(JsonElement? answer)
        {
            return answer is JsonElement json && json.TryGetProperty("lan", out var found)
                ? found.EnumerateArray().Select(a => a.GetString()).ToList() : new List<string>();
        }

        private static string Megabytes(string memory)
        {
            return long.TryParse(memory.Split(' ')[0], out var kilobytes) ? kilobytes / 1024 + " " + Text.Of("megabytes") : "?";
        }

        // --- The service -------------------------------------------------------

        // Null when the service is still not there after 15 seconds. The TV may have
        // ended it: then it is started first, and takes a moment to listen.
        private async Task<JsonElement?> Order(string target)
        {
            var clock = Stopwatch.StartNew();
            for (var i = 0; ; i++)
            {
                var answer = await service.Ask("POST", target);
                if (answer != null || clock.Elapsed.TotalSeconds > 15) return answer;
                if (i % 5 == 0) LaunchService();
                await Task.Delay(1000);
            }
        }

        private async Task Start()
        {
            if (busy) return;
            busy = wanted = true;
            fresh = false;
            Show("starting", null);
            var answer = await Order("/start");
            busy = false;
            Show(answer == null ? "service" : String(answer, "state"), answer);
        }

        private async Task Stop()
        {
            if (busy) return;
            busy = true;
            wanted = fresh = false;
            Show("stopping", null);
            var answer = await Order("/stop");
            busy = false;
            Show(answer == null ? "service" : String(answer, "state"), answer);
        }

        private async Task Decide(string id, bool allow)
        {
            await service.Ask("POST", "/answer?id=" + Uri.EscapeDataString(id) + "&allow=" + (allow ? "1" : "0"));
            await Poll();
        }

        private async Task Poll()
        {
            if (busy || asking) return;
            asking = true;
            var answer = await service.Ask("GET", "/status");
            asking = false;
            if (busy) return;
            if (answer == null)
            {
                silent++;
                if (silent % 5 == 0) LaunchService(); // the TV may have ended it
                if (silent > 8 && last != "failed") Show("service", null);
                return;
            }
            silent = 0;
            var name = String(answer, "state");
            var starts = fresh && (name == "stopped" || name == "crashed" || String(answer, "outdated") == "True");
            fresh = false;
            // A failed start's reason stays on the screen until a server runs.
            if (starts) await Start(); else if (last != "failed" || name == "running") Show(name, answer);
            if (!busy && last == "running" && visible) await Pair();
        }

        // A code for a phone: the first, or one in place of a code that the server is
        // about to forget (it knows one for 5 minutes) or that has the TV's old
        // address. The server does not tell when a phone has used it.
        private async Task Pair()
        {
            if (pairing) return;
            var lan = Addresses(latest).FirstOrDefault() ?? "";
            var known = String(pair, "url");
            if (known == "" && lan == "") return;
            if (clock.Elapsed.TotalSeconds - paired < (known == "" ? 10 : 270) && (known == "" || known.StartsWith("http://" + lan + ":"))) return;
            paired = clock.Elapsed.TotalSeconds;
            pairing = true;
            var made = await service.Ask("POST", "/pair");
            pairing = false;
            if (busy || !visible || last != "running") return;
            pair = made;
            unpaired = lan != "" && String(pair, "qr") == "";
            Show("running", latest);
        }

        // --- The remote --------------------------------------------------------

        private void OnKey(object sender, Window.KeyEventArgs e)
        {
            var name = e.Key.KeyPressedName;
            // Meant for what the request has just taken the place of.
            if (request != "" && DateTime.UtcNow - changed < TimeSpan.FromSeconds(0.7)) return;
            if (e.Key.State == Key.StateType.Up)
            {
                // On release: a key held down is one press. One that comes right
                // after a change of the buttons was meant for the earlier ones.
                var ok = name == "Return" || name == "Select";
                var back = name == "XF86Back" || name == "Escape";
                if (support != null)
                {
                    if (back || ok && support.Done) CloseSupport();
                    return;
                }
                if (ok && focus >= 0 && focus < buttons.Count &&
                    DateTime.UtcNow - changed > TimeSpan.FromSeconds(0.7)) buttons[focus].press();
                if (back) Exit();
                return;
            }
            var step = name == "Left" || name == "Up" ? -1 : name == "Right" || name == "Down" ? 1 : 0;
            if (support != null)
            {
                if (step != 0) support.Move(step);
                return;
            }
            if (step == 0 || buttons.Count == 0) return;
            focus = Math.Max(0, Math.Min(buttons.Count - 1, focus + step));
            Paint();
        }

        private static void Main(string[] args)
        {
            new Program().Run(args);
        }
    }
}
