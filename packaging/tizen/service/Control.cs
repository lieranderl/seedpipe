// How the screen's app, and a developer's computer, reach the service: HTTP on
// one port, with a key that both apps of the package read from its data folder.
// A test package for the developer's own TV has a second key, made by build.sh:
// a retail TV gives a computer neither logs nor files.
using System;
using System.Collections.Generic;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace Seedpipe
{
    internal sealed class Control
    {
        public const int Port = 7374;
        private readonly Engine engine;
        private readonly string key;
        private readonly string developerKey;

        public Control(Engine engine)
        {
            this.engine = engine;
            var file = Path.Combine(engine.DataDir, "control-key");
            key = Files.Read(file);
            if (string.IsNullOrEmpty(key))
            {
                key = Engine.Random(24);
                Files.WritePrivate(file, key);
            }
            developerKey = engine.Build("key");
        }

        public void Listen()
        {
            if (!TryListen(true)) _ = Task.Run(async () => { do await Task.Delay(2000); while (!TryListen(false)); });
        }

        // False while the port is taken, as by a service that the TV is still ending.
        private bool TryListen(bool note)
        {
            // Only a package with a developer's key is reachable from outside. No
            // SO_REUSEADDR: .NET would let another app share the port, and get the key.
            var listener = new TcpListener(string.IsNullOrEmpty(developerKey) ? IPAddress.Loopback : IPAddress.Any, Port);
            try { listener.Start(); }
            catch (SocketException e)
            {
                if (note) engine.Note("port " + Port + ": " + e.SocketErrorCode);
                return false;
            }
            Task.Run(async () =>
            {
                while (true)
                {
                    TcpClient client;
                    try { client = await listener.AcceptTcpClientAsync(); }
                    catch (SocketException) { await Task.Delay(1000); continue; }
                    _ = Task.Run(() => Serve(client));
                }
            });
            return true;
        }

        private static bool Same(string a, string b)
        {
            return !string.IsNullOrEmpty(b) &&
                CryptographicOperations.FixedTimeEquals(Encoding.UTF8.GetBytes(a), Encoding.UTF8.GetBytes(b));
        }

        private async Task Serve(TcpClient client)
        {
            using (client)
            {
                try
                {
                    client.ReceiveTimeout = client.SendTimeout = 10000;
                    var stream = client.GetStream();
                    var head = await ReadHead(stream);
                    if (head == null) return;
                    var lines = head.Split("\r\n");
                    var first = lines[0].Split(' ');
                    var given = "";
                    foreach (var line in lines)
                        if (line.StartsWith("X-Seedpipe-Key:", StringComparison.OrdinalIgnoreCase)) given = line.Substring(15).Trim();
                    if (first.Length < 2) return;
                    if (!Same(given, key) && !Same(given, developerKey))
                    {
                        await Answer(stream, "403 Forbidden", "text/plain", "key\n");
                        return;
                    }
                    var target = first[1].Split('?');
                    var query = Query(target.Length > 1 ? target[1] : "");
                    switch (first[0] + " " + target[0])
                    {
                        case "GET /status": await Json(stream, await engine.Status()); break;
                        case "POST /start": await Json(stream, await engine.Start()); break;
                        case "POST /stop": await Json(stream, await engine.Stop()); break;
                        case "POST /answer":
                            await Json(stream, await engine.Answer(query.GetValueOrDefault("id", ""), query.GetValueOrDefault("allow", "") == "1"));
                            break;
                        case "POST /pair": await Json(stream, await engine.Pair()); break;
                        case "GET /report": await Answer(stream, "200 OK", "text/plain; charset=utf-8", await engine.Report(query.GetValueOrDefault("screen", ""))); break;
                        default: await Answer(stream, "404 Not Found", "text/plain", "?\n"); break;
                    }
                }
                catch (Exception e) when (e is IOException || e is SocketException || e is ObjectDisposedException) { /* gone */ }
                catch (Exception e) { engine.Note("control: " + e); }
            }
        }

        private static Dictionary<string, string> Query(string text)
        {
            var found = new Dictionary<string, string>();
            foreach (var part in text.Split('&', StringSplitOptions.RemoveEmptyEntries))
            {
                var at = part.IndexOf('=');
                if (at > 0) found[part.Substring(0, at)] = Uri.UnescapeDataString(part.Substring(at + 1).Replace('+', ' '));
            }
            return found;
        }

        // The request up to its empty line, or null. No request has a body.
        private static async Task<string> ReadHead(NetworkStream stream)
        {
            var buffer = new byte[8192];
            var length = 0;
            using (var late = new CancellationTokenSource(10000))
            using (late.Token.Register(stream.Dispose))
            {
                while (length < buffer.Length)
                {
                    var read = await stream.ReadAsync(buffer, length, buffer.Length - length);
                    if (read == 0) return null;
                    length += read;
                    var text = Encoding.ASCII.GetString(buffer, 0, length);
                    var end = text.IndexOf("\r\n\r\n", StringComparison.Ordinal);
                    if (end >= 0) return text.Substring(0, end);
                }
            }
            return null;
        }

        private static Task Json(Stream stream, Dictionary<string, object> answer)
        {
            return Answer(stream, "200 OK", "application/json", JsonSerializer.Serialize(answer));
        }

        private static async Task Answer(Stream stream, string status, string type, string body)
        {
            var bytes = Encoding.UTF8.GetBytes(body);
            var head = Encoding.ASCII.GetBytes("HTTP/1.1 " + status + "\r\nContent-Type: " + type +
                "\r\nContent-Length: " + bytes.Length + "\r\nConnection: close\r\n\r\n");
            await stream.WriteAsync(head, 0, head.Length);
            await stream.WriteAsync(bytes, 0, bytes.Length);
            await stream.FlushAsync();
        }
    }
}
