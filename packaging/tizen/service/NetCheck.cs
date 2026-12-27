// The report's look at the network, for a server that finds no peers: whether
// names are looked up, by whom, and whether packets come back.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading.Tasks;

namespace Seedpipe
{
    internal static class NetCheck
    {
        private const int Wait = 6000;
        private static readonly string[] Names = { "dht.transmissionbt.com", "router.bittorrent.com" };
        private static readonly (string, int)[] Dht = {
            ("dht.transmissionbt.com", 6881), ("router.bittorrent.com", 6881), ("dht.libtorrent.org", 25401)
        };

        private static async Task<string> Timed(string title, Func<Task<string>> run)
        {
            var clock = Stopwatch.StartNew();
            string result;
            try
            {
                var task = run();
                _ = task.ContinueWith(t => t.Exception, TaskContinuationOptions.OnlyOnFaulted); // seen, when it comes late
                result = await Task.WhenAny(task, Task.Delay(Wait)) == task ? await task : "no answer";
            }
            catch (SocketException e) { result = e.SocketErrorCode.ToString(); }
            catch (Exception e) { result = e.GetType().Name; }
            return title + " " + result + ", " + clock.ElapsedMilliseconds + " ms";
        }

        private static async Task<string> Name(string name)
        {
            return string.Join(" ", (await Dns.GetHostAddressesAsync(name)).Take(3).Select(a => a.ToString()));
        }

        // Asks the name server on this address as a static program does.
        private static async Task<string> Ask(string server, string name, byte type)
        {
            var question = new List<byte> { 0, type, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0 };
            foreach (var part in name.Split('.'))
            {
                question.Add((byte)part.Length);
                question.AddRange(Encoding.ASCII.GetBytes(part));
            }
            question.AddRange(new byte[] { 0, 0, type, 0, 1 });
            using (var socket = new UdpClient(server, 53))
            {
                await socket.SendAsync(question.ToArray(), question.Count);
                var answer = (await socket.ReceiveAsync()).Buffer;
                return "code " + (answer[3] & 15) + " with " + answer[7];
            }
        }

        private static async Task<string> Ping(string host, int port)
        {
            var packet = Encoding.ASCII.GetBytes("d1:ad2:id20:abcdefghij0123456789e1:q4:ping1:t2:aa1:y1:qe");
            using (var socket = new UdpClient(AddressFamily.InterNetwork))
            {
                await socket.SendAsync(packet, packet.Length, host, port);
                await socket.ReceiveAsync();
                return "answer";
            }
        }

        private static async Task<string> Connect(string host, int port)
        {
            using (var socket = new TcpClient(AddressFamily.InterNetwork))
            {
                await socket.ConnectAsync(host, port);
                return "open";
            }
        }

        public static async Task<List<string>> Run()
        {
            var servers = (Files.Read("/etc/resolv.conf") ?? "").Split('\n')
                .Where(l => l.StartsWith("nameserver ")).Select(l => l.Substring(11).Trim())
                .Append("127.0.0.1").Distinct().Where(s => IPAddress.TryParse(s, out var a) && a.AddressFamily == AddressFamily.InterNetwork).Take(4);
            var names = Task.WhenAll(Names.Select(n => Timed(n, () => Name(n))));
            var asked = Task.WhenAll(servers.SelectMany(s => new[] {
                Timed(s + " A", () => Ask(s, Names[0], 1)), Timed(s + " AAAA", () => Ask(s, Names[0], 28))
            }));
            var dht = Task.WhenAll(Dht.Select(d => Timed(d.Item1, () => Ping(d.Item1, d.Item2))));
            var tracker = Timed("tracker.opentrackr.org", () => Connect("tracker.opentrackr.org", 1337));
            return new List<string>
            {
                "names by the TV: " + string.Join("; ", await names),
                "asked directly: " + string.Join("; ", await asked),
                "UDP out, DHT: " + string.Join("; ", await dht),
                "TCP out: " + await tracker
            };
        }
    }
}
