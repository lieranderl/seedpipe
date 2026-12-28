using System;
using System.Collections.Generic;
using System.Linq;
using Tizen.NUI;
using Tizen.NUI.BaseComponents;

namespace Seedpipe
{
    // The ways to donate in a list, and beside it the QR code of the one in focus,
    // as in the Android TV app. Crypto goes by the README: an installed app keeps
    // what it was built with, and a transfer to an address no longer in use is lost.
    internal sealed class Support
    {
        // The likeliest to work for the reader first.
        private static readonly (string name, string hint, string url)[] Methods = new[]
        {
            ("Ko-fi", "kofi", "https://ko-fi.com/Y7A52CL4UC"),
            ("ЮMoney", "yoomoney", "https://yoomoney.ru/fundraise/1M7MNPHO2G2.261217"),
            ("crypto", "cryptoHint", "https://github.com/lieranderl/seedpipe#support-the-project")
        }.OrderBy(m => Text.Russian && m.Item2 == "yoomoney" ? 0 : 1).ToArray();

        private readonly View screen;
        private readonly QrSquare code;
        private readonly TextLabel address;
        private readonly List<(View row, TextLabel hint)> rows = new List<(View, TextLabel)>();
        private readonly List<(View parent, View part)> parts = new List<(View, View)>();
        private int focus; // the last one is Done
        private int shown; // whose code it is

        public Support()
        {
            screen = new View { Size2D = new Size2D(1920, 1080), BackgroundColor = Program.Ground };
            code = new QrSquare(screen, 407, 253, 14);
            Label(screen, 774, 130, 1026, 80, 56, Program.Bright, Text.Of("support"));
            Label(screen, 774, 218, 1026, 84, 30, Program.Dim, Text.Of("supportWhy"));
            Label(screen, 774, 308, 1026, 45, 30, Program.Bright, Text.Of("supportScan"));
            foreach (var (name, hint, _) in Methods)
            {
                var row = new View { Position2D = new Position2D(774, 372 + rows.Count * 128), Size2D = new Size2D(1026, 112) };
                Put(screen, row);
                Label(row, 28, 10, 970, 52, 38, Program.Bright, Text.Of(name));
                rows.Add((row, Label(row, 28, 64, 970, 40, 28, Program.Dim, Text.Of(hint))));
            }
            // In full, for whoever types it in.
            address = Label(screen, 802, 762, 998, 40, 26, Program.Dim, "");
            var done = Label(screen, 774, 850, 420, 84, 34, Program.Bright, Text.Of("done"));
            done.HorizontalAlignment = HorizontalAlignment.Center;
            done.VerticalAlignment = VerticalAlignment.Center;
            rows.Add((done, null));
            Move(0);
            Window.Instance.GetDefaultLayer().Add(screen);
        }

        public bool Done => focus == Methods.Length;

        // The code and the address together; Done leaves them as they are.
        public void Move(int step)
        {
            focus = Math.Max(0, Math.Min(rows.Count - 1, focus + step));
            if (!Done) shown = focus;
            for (var i = 0; i < rows.Count; i++)
            {
                rows[i].row.BackgroundColor = i == focus ? Program.Focused : i == shown ? Program.Selected : Program.Idle;
                if (rows[i].hint != null) rows[i].hint.TextColor = i == focus ? Program.Bright : Program.Dim;
            }
            var url = Methods[shown].url;
            code.Draw(url, Qr.Encode(url));
            address.Text = url;
        }

        public void Close()
        {
            Window.Instance.GetDefaultLayer().Remove(screen);
            code.Draw("", null);
            // A row's own parts before the row.
            foreach (var (parent, part) in Enumerable.Reverse(parts))
            {
                parent.Remove(part);
                part.Dispose();
            }
            screen.Dispose();
        }

        private TextLabel Label(View parent, int x, int y, int width, int height, int size, Color color, string text)
        {
            var label = Program.Label(x, y, width, height, size, color);
            label.Text = text;
            Put(parent, label);
            return label;
        }

        private void Put(View parent, View part)
        {
            parent.Add(part);
            parts.Add((parent, part));
        }
    }
}
