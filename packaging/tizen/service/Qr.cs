// A QR code for a short address. Always version 4, level M and mask 0: 33 by 33
// modules, which hold up to 62 bytes. A reader finds the mask in the code itself.
using System;
using System.Linq;
using System.Text;

namespace Seedpipe
{
    internal static class Qr
    {
        private const int Size = 33;
        private const int Blocks = 2;
        private const int BlockData = 32;
        private const int BlockCheck = 18;

        // Its rows, "1" for a dark module, without the light border that a reader
        // needs around them. Null when the text is too long.
        public static string[] Encode(string text)
        {
            var bytes = Encoding.UTF8.GetBytes(text);
            if (bytes.Length > Blocks * BlockData - 2) return null;
            // Four bits say "bytes", eight how many; the last four end the text.
            var data = new byte[Blocks * BlockData];
            data[0] = (byte)(0x40 | bytes.Length >> 4);
            data[1] = (byte)(bytes.Length << 4);
            for (var i = 0; i < bytes.Length; i++)
            {
                data[i + 1] |= (byte)(bytes[i] >> 4);
                data[i + 2] = (byte)(bytes[i] << 4);
            }
            for (var i = bytes.Length + 2; i < data.Length; i++) data[i] = (byte)((i - bytes.Length) % 2 == 0 ? 0xEC : 0x11);

            // The blocks take turns: first their data, then their check bytes.
            var blocks = Enumerable.Range(0, Blocks).Select(b => data.Skip(b * BlockData).Take(BlockData).ToArray()).ToArray();
            var checks = blocks.Select(Check).ToArray();
            var all = Enumerable.Range(0, BlockData).SelectMany(i => blocks.Select(b => b[i]))
                .Concat(Enumerable.Range(0, BlockCheck).SelectMany(i => checks.Select(c => c[i]))).ToArray();
            return Draw(all);
        }

        // Reed-Solomon check bytes: the rest of a division in GF(2^8) mod 0x11D.
        private static byte[] Check(byte[] data)
        {
            var divisor = new byte[BlockCheck]; // without its leading 1
            divisor[BlockCheck - 1] = 1;
            byte root = 1;
            for (var i = 0; i < BlockCheck; i++, root = Times(root, 2))
                for (var j = 0; j < BlockCheck; j++)
                    divisor[j] = (byte)(Times(divisor[j], root) ^ (j + 1 < BlockCheck ? divisor[j + 1] : 0));
            var rest = new byte[BlockCheck];
            foreach (var value in data)
            {
                var factor = (byte)(value ^ rest[0]);
                for (var j = 0; j < BlockCheck; j++)
                    rest[j] = (byte)((j + 1 < BlockCheck ? rest[j + 1] : 0) ^ Times(divisor[j], factor));
            }
            return rest;
        }

        private static byte Times(byte a, byte b)
        {
            var product = 0;
            for (var i = 7; i >= 0; i--) product = product << 1 ^ (product >> 7) * 0x11D ^ (b >> i & 1) * a;
            return (byte)product;
        }

        private static string[] Draw(byte[] all)
        {
            var dark = new bool[Size, Size]; // [y, x]
            var taken = new bool[Size, Size]; // not for data
            void Set(int x, int y, bool on)
            {
                if (x < 0 || y < 0 || x >= Size || y >= Size) return;
                dark[y, x] = on;
                taken[y, x] = true;
            }
            for (var i = 0; i < Size; i++) { Set(6, i, i % 2 == 0); Set(i, 6, i % 2 == 0); }
            // The three corners with their light edge, and the small square.
            foreach (var (x, y, reach) in new[] { (3, 3, 4), (Size - 4, 3, 4), (3, Size - 4, 4), (Size - 7, Size - 7, 2) })
                for (var dy = -reach; dy <= reach; dy++)
                    for (var dx = -reach; dx <= reach; dx++)
                    {
                        var ring = Math.Max(Math.Abs(dx), Math.Abs(dy));
                        Set(x + dx, y + dy, reach == 2 ? ring != 1 : ring != 2 && ring != 4);
                    }
            // Level M with mask 0, twice: 15 bits that are the same for every code.
            const int format = 0x5412;
            bool Bit(int i) => (format >> i & 1) == 1;
            for (var i = 0; i < 6; i++) Set(8, i, Bit(i));
            Set(8, 7, Bit(6));
            Set(8, 8, Bit(7));
            Set(7, 8, Bit(8));
            for (var i = 9; i < 15; i++) Set(14 - i, 8, Bit(i));
            for (var i = 0; i < 8; i++) Set(Size - 1 - i, 8, Bit(i));
            for (var i = 8; i < 15; i++) Set(8, Size - 15 + i, Bit(i));
            Set(8, Size - 8, true);

            // The bits go up and down in columns two wide, from the right.
            var at = 0;
            for (var right = Size - 1; right > 0; right -= 2)
            {
                if (right == 6) right--;
                for (var step = 0; step < Size; step++)
                    for (var x = right; x > right - 2; x--)
                    {
                        var y = (right + 1 & 2) == 0 ? Size - 1 - step : step;
                        if (taken[y, x]) continue;
                        var bit = at < all.Length * 8 && (all[at / 8] >> 7 - at % 8 & 1) == 1;
                        dark[y, x] = bit ^ (x + y) % 2 == 0;
                        at++;
                    }
            }
            return Enumerable.Range(0, Size)
                .Select(y => string.Concat(Enumerable.Range(0, Size).Select(x => dark[y, x] ? '1' : '0'))).ToArray();
        }
    }
}
