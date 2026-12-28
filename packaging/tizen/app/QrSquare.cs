using System.Collections.Generic;
using Tizen.NUI;
using Tizen.NUI.BaseComponents;

namespace Seedpipe
{
    // A QR code with the light border it needs: a white square, and on it each
    // row's dark stretches.
    internal sealed class QrSquare
    {
        private readonly View parent;
        private readonly int center;
        private readonly int top;
        private readonly int module; // the smallest square, in pixels
        private readonly List<View> dark = new List<View>();
        private View square;
        private string drawn = ""; // its address

        public QrSquare(View parent, int center, int top, int module)
        {
            this.parent = parent;
            this.center = center;
            this.top = top;
            this.module = module;
        }

        // An empty address takes it off the screen.
        public void Draw(string url, string[] rows)
        {
            if (url == drawn) return;
            drawn = url;
            if (square != null)
            {
                parent.Remove(square);
                foreach (var part in dark)
                {
                    square.Remove(part);
                    part.Dispose();
                }
                dark.Clear();
                square.Dispose();
                square = null;
            }
            if (url == "" || rows == null) return;
            var side = (rows.Length + 8) * module;
            square = Square(center - side / 2, top, side, side, new Color(1, 1, 1, 1));
            for (var y = 0; y < rows.Length; y++)
                for (int x = 0, end; x < rows.Length; x = end + 1)
                {
                    for (end = x; end < rows.Length && rows[y][end] == '1';) end++;
                    if (end == x) continue;
                    var part = Square((x + 4) * module, (y + 4) * module, (end - x) * module, module, new Color(0, 0, 0, 1));
                    square.Add(part);
                    dark.Add(part);
                }
            parent.Add(square);
        }

        private static View Square(int x, int y, int width, int height, Color color)
        {
            return new View { Position2D = new Position2D(x, y), Size2D = new Size2D(width, height), BackgroundColor = color };
        }
    }
}
