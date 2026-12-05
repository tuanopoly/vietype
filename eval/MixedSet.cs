// Scores M1 mixed Vietnamese/English sentence sets through the app's Composer.
// Holds the row parser, the SHA-256 split hash, the tuning loader checks, and the scorer.
// Build and run the tuning half with eval\run-mixed.cmd.

using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text;
using Vietype;

static class MixedSet
{
    public const string SetName = "m1-v1";
    public static readonly string[] Kinds = { "vi", "vi+en", "en", "en+vi" };

    static readonly string[] ShortGroupNames = {
        "marked",
        "Telex would change",
        "Telex leaves alone",
        "no letters",
        "marks keys do not give",
        "off keyboard",
    };

    public class Row
    {
        public string H;
        public string Kind;
        public int SpanStart;
        public int SpanCount;
        public string Text;

        internal int KindIndex;
        internal byte FirstByte;
        internal bool SpanUnseen;
        internal string[] Want;
        internal int[][] Groups;
    }

    public class Counts
    {
        public int[] KindLines = new int[4];
        public int[] KindWords = new int[4];
        public int[] KindWrong = new int[4];
        public int[] KindInsertedTotal = new int[4];
        public int[] KindInsertedWrong = new int[4];
        public int[] GroupTotal = new int[6];
        public int[] GroupWrong = new int[6];
        public int MisalignedLines;
        public int BrokenLines;
        public int InsertedUnseenTotal;
        public int InsertedUnseenWrong;

        public int TotalLines { get { return KindLines[0] + KindLines[1] + KindLines[2] + KindLines[3]; } }
        public int TotalWords { get { return KindWords[0] + KindWords[1] + KindWords[2] + KindWords[3]; } }
        public int TotalWrong { get { return KindWrong[0] + KindWrong[1] + KindWrong[2] + KindWrong[3]; } }
        public int TotalInsertedTotal { get { return KindInsertedTotal[0] + KindInsertedTotal[1] + KindInsertedTotal[2] + KindInsertedTotal[3]; } }
        public int TotalInsertedWrong { get { return KindInsertedWrong[0] + KindInsertedWrong[1] + KindInsertedWrong[2] + KindInsertedWrong[3]; } }
        public int EngineOtherWords { get { return GroupTotal[PublicText.EngineOther]; } }
        public int NotAligned { get { return MisalignedLines + BrokenLines; } }
    }

    class Detail
    {
        public Dictionary<string, int> Errors = new Dictionary<string, int>(StringComparer.Ordinal);
        public Dictionary<string, int> ErrorGroup = new Dictionary<string, int>(StringComparer.Ordinal);
        public Dictionary<string, List<string>> Examples = new Dictionary<string, List<string>>(StringComparer.Ordinal);
        public List<string> NotAlignedExamples = new List<string>();
    }

    internal static SHA256 CreateSha256()
    {
        return new SHA256CryptoServiceProvider();
    }

    internal static char ToLowerChar(char c)
    {
        if (c >= 'A' && c <= 'Z') return (char)(c + 32);
        if (c == 'Đ') return 'đ';
        int idx = Engine.Upper.IndexOf(c);
        if (idx >= 0) return Engine.Lower[idx];
        return c;
    }

    internal static string ToLower(string s)
    {
        var sb = new StringBuilder(s.Length);
        for (int i = 0; i < s.Length; i++) sb.Append(ToLowerChar(s[i]));
        return sb.ToString();
    }

    static bool IsKeyChar(char lc)
    {
        return (lc >= 'a' && lc <= 'z') || (lc >= '0' && lc <= '9') || lc == 'đ' || Engine.Lower.IndexOf(lc) >= 0;
    }

    public static string Key(string text)
    {
        string s = text.Normalize(NormalizationForm.FormC);
        var sb = new StringBuilder(s.Length);
        bool needSpace = false;
        for (int i = 0; i < s.Length; i++)
        {
            char lc = ToLowerChar(s[i]);
            if (IsKeyChar(lc))
            {
                if (needSpace && sb.Length > 0) sb.Append(' ');
                needSpace = false;
                sb.Append(lc);
            }
            else
            {
                needSpace = true;
            }
        }
        return sb.ToString();
    }

    internal static byte[] Sha256Utf8(SHA256 sha, string s)
    {
        return sha.ComputeHash(Encoding.UTF8.GetBytes(s));
    }

    internal static string Hex12(byte[] digest)
    {
        var sb = new StringBuilder(12);
        for (int i = 0; i < 6; i++) sb.AppendFormat(CultureInfo.InvariantCulture, "{0:x2}", digest[i]);
        return sb.ToString();
    }

    public static string KeyHashHex12(string text)
    {
        using (SHA256 sha = CreateSha256())
            return Hex12(Sha256Utf8(sha, Key(text)));
    }

    public static byte Bucket(string text)
    {
        using (SHA256 sha = CreateSha256())
            return Sha256Utf8(sha, Key(text))[0];
    }

    internal static bool IsLockedOnlyWord(SHA256 sha, string word)
    {
        return Sha256Utf8(sha, "word:" + word)[0] < 64;
    }

    public static bool IsLockedOnlyWord(string word)
    {
        using (SHA256 sha = CreateSha256())
            return IsLockedOnlyWord(sha, word);
    }

    internal static string FileSha256Hex12(string path)
    {
        using (SHA256 sha = CreateSha256())
        using (FileStream fs = File.OpenRead(path))
            return Hex12(sha.ComputeHash(fs));
    }

    static bool IsLowerHex(string s)
    {
        for (int i = 0; i < s.Length; i++)
        {
            char c = s[i];
            if (!((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f'))) return false;
        }
        return true;
    }

    static bool IsAsciiDigits(string s)
    {
        if (s.Length == 0) return false;
        for (int i = 0; i < s.Length; i++)
            if (s[i] < '0' || s[i] > '9') return false;
        return true;
    }

    internal static string SpanWord(Row row)
    {
        if (row.SpanCount <= 0) return "";
        if (row.SpanCount == 1) return ToLower(PublicText.Core(row.Want[row.SpanStart]));
        var sb = new StringBuilder();
        for (int j = 0; j < row.SpanCount; j++)
        {
            if (j > 0) sb.Append(' ');
            sb.Append(ToLower(PublicText.Core(row.Want[row.SpanStart + j])));
        }
        return sb.ToString();
    }

    static void PrepareRow(Row row, SHA256 sha)
    {
        if (row.Want == null) row.Want = row.Text.Split(' ');
        if (row.KindIndex < 0 || row.KindIndex >= Kinds.Length || Kinds[row.KindIndex] != row.Kind)
            row.KindIndex = Array.IndexOf(Kinds, row.Kind);
        if (row.Groups == null)
        {
            row.Groups = new int[2][];
            for (int order = 0; order < 2; order++)
            {
                var g = new int[row.Want.Length];
                for (int i = 0; i < row.Want.Length; i++)
                    g[i] = row.Want[i].Length == 0 ? -1 : PublicText.Group(row.Want[i], order);
                row.Groups[order] = g;
            }
        }
        if (sha != null && row.SpanCount > 0)
            row.SpanUnseen = IsLockedOnlyWord(sha, SpanWord(row));
    }

    internal static Row ParseRow(string line, string sourceName, int lineNo, SHA256 sha)
    {
        string[] fields = line.Split('\t');
        if (fields.Length != 4)
            throw new InvalidDataException(string.Format("{0}:{1}: expected 4 tab-separated fields, got {2}", sourceName, lineNo, fields.Length));

        string h = fields[0];
        string kind = fields[1];
        string span = fields[2];
        string text = fields[3];

        int colon = h.IndexOf(':');
        if (colon != 12)
            throw new InvalidDataException(string.Format("{0}:{1} ({2}): malformed h", sourceName, lineNo, h));
        string hex12 = h.Substring(0, 12);
        string idPart = h.Substring(13);
        if (!IsLowerHex(hex12) || !IsAsciiDigits(idPart))
            throw new InvalidDataException(string.Format("{0}:{1} ({2}): malformed h", sourceName, lineNo, h));
        byte firstByte = byte.Parse(hex12.Substring(0, 2), NumberStyles.HexNumber, CultureInfo.InvariantCulture);

        int kindIdx = Array.IndexOf(Kinds, kind);
        if (kindIdx < 0)
            throw new InvalidDataException(string.Format("{0}:{1} ({2}): invalid kind '{3}'", sourceName, lineNo, h, kind));

        if (string.IsNullOrEmpty(text))
            throw new InvalidDataException(string.Format("{0}:{1} ({2}): empty text", sourceName, lineNo, h));

        string[] want = text.Split(' ');
        int spanStart = -1;
        int spanCount = 0;
        if (kindIdx == 0 || kindIdx == 2)
        {
            if (span != "-")
                throw new InvalidDataException(string.Format("{0}:{1} ({2}): pure row has span '{3}'", sourceName, lineNo, h, span));
        }
        else
        {
            int sc = span.IndexOf(':');
            if (sc <= 0 || sc >= span.Length - 1)
                throw new InvalidDataException(string.Format("{0}:{1} ({2}): invalid span '{3}'", sourceName, lineNo, h, span));
            if (!int.TryParse(span.Substring(0, sc), NumberStyles.None, CultureInfo.InvariantCulture, out spanStart) ||
                !int.TryParse(span.Substring(sc + 1), NumberStyles.None, CultureInfo.InvariantCulture, out spanCount) ||
                spanCount <= 0 || spanStart + spanCount > want.Length)
                throw new InvalidDataException(string.Format("{0}:{1} ({2}): span '{3}' out of range", sourceName, lineNo, h, span));
        }

        var row = new Row
        {
            H = h,
            Kind = kind,
            SpanStart = spanStart,
            SpanCount = spanCount,
            Text = text,
            KindIndex = kindIdx,
            FirstByte = firstByte,
            Want = want,
        };
        if (sha != null && spanCount > 0)
            row.SpanUnseen = IsLockedOnlyWord(sha, SpanWord(row));
        return row;
    }

    internal static List<Row> ParseRows(IEnumerable<string> lines, string sourceName)
    {
        var rows = new List<Row>();
        using (SHA256 sha = CreateSha256())
        {
            int lineNo = 0;
            foreach (string line in lines)
            {
                lineNo++;
                rows.Add(ParseRow(line, sourceName, lineNo, sha));
            }
        }
        return rows;
    }

    public static List<Row> LoadTuning(string path)
    {
        return LoadTuning(File.ReadLines(path, Encoding.UTF8), path);
    }

    public static List<Row> LoadTuning(IEnumerable<string> lines, string sourceName)
    {
        var rows = new List<Row>();
        using (SHA256 sha = CreateSha256())
        {
            int lineNo = 0;
            foreach (string line in lines)
            {
                lineNo++;
                Row row = ParseRow(line, sourceName, lineNo, sha);
                if ((row.FirstByte & 1) != 0)
                    throw new InvalidDataException(string.Format("{0}:{1} ({2}): odd hash byte 0x{3:x2} is not allowed in tuning", sourceName, lineNo, row.H, row.FirstByte));
                if (row.KindIndex == 0 || row.KindIndex == 2)
                {
                    string expected = Hex12(Sha256Utf8(sha, Key(row.Text)));
                    string actual = row.H.Substring(0, 12);
                    if (!string.Equals(expected, actual, StringComparison.Ordinal))
                        throw new InvalidDataException(string.Format("{0}:{1} ({2}): text hash {3} does not match h", sourceName, lineNo, row.H, expected));
                }
                rows.Add(row);
            }
        }
        if (rows.Count == 0)
            throw new InvalidDataException(string.Format("{0}: file has no rows", sourceName));
        return rows;
    }

    static bool TokensEqual(string want, string have)
    {
        return want == have || PublicText.Canon(want) == PublicText.Canon(have);
    }

    static void AddCount(Dictionary<string, int> d, string k)
    {
        int n;
        d.TryGetValue(k, out n);
        d[k] = n + 1;
    }

    static Counts ScoreInternal(IList<Row> rows, Func<Composer> newComposer, Detail detail)
    {
        var c = new Counts();
        using (SHA256 sha = CreateSha256())
        {
            for (int r = 0; r < rows.Count; r++)
            {
                Row row = rows[r];
                if (row.Groups == null) PrepareRow(row, sha);
                int k = row.KindIndex;
                c.KindLines[k]++;
                string[] want = row.Want;

                for (int order = 0; order < 2; order++)
                {
                    bool broken;
                    string gotLine = PublicText.TypeLine(row.Text, newComposer(), order, out broken);
                    string[] have = gotLine.Split(' ');
                    int[] g = row.Groups[order];
                    bool aligned = !broken && have.Length == want.Length;

                    if (broken) c.BrokenLines++;
                    else if (have.Length != want.Length) c.MisalignedLines++;

                    if (!aligned && detail != null && detail.NotAlignedExamples.Count < 200)
                    {
                        detail.NotAlignedExamples.Add(string.Format(
                            "  [{0}] {1} ({2}, order {3})\n    want: {4}\n    got:  {5}",
                            broken ? "broken" : "word-count", row.H, row.Kind, order, row.Text, gotLine));
                    }

                    for (int i = 0; i < want.Length; i++)
                    {
                        int gi = g[i];
                        if (gi < 0) continue;
                        c.GroupTotal[gi]++;
                        if (gi > PublicText.NoLetters) continue;
                        c.KindWords[k]++;
                        bool ok = aligned && TokensEqual(want[i], have[i]);
                        if (ok) continue;

                        c.GroupWrong[gi]++;
                        c.KindWrong[k]++;
                        if (aligned && detail != null)
                        {
                            string wCore = PublicText.Core(want[i]);
                            if (wCore.Length == 0) wCore = want[i];
                            string hCore = PublicText.Core(have[i]);
                            if (hCore.Length == 0) hCore = have[i];
                            string key = wCore + " -> " + hCore;
                            AddCount(detail.Errors, key);
                            detail.ErrorGroup[key] = gi;
                            List<string> ex;
                            if (!detail.Examples.TryGetValue(key, out ex))
                                detail.Examples[key] = ex = new List<string>();
                            if (ex.Count < 2)
                                ex.Add(string.Format("{0} ({1}, order {2}): {3}", row.H, row.Kind, order, row.Text));
                        }
                    }

                    if (row.SpanCount > 0)
                    {
                        c.KindInsertedTotal[k]++;
                        if (row.SpanUnseen) c.InsertedUnseenTotal++;
                        bool spanOk = aligned;
                        if (spanOk)
                        {
                            for (int j = 0; j < row.SpanCount; j++)
                            {
                                int idx = row.SpanStart + j;
                                if (!TokensEqual(want[idx], have[idx]))
                                {
                                    spanOk = false;
                                    break;
                                }
                            }
                        }
                        if (!spanOk)
                        {
                            c.KindInsertedWrong[k]++;
                            if (row.SpanUnseen) c.InsertedUnseenWrong++;
                        }
                    }
                }
            }
        }
        return c;
    }

    public static Counts Score(IList<Row> rows, Func<Composer> newComposer)
    {
        return ScoreInternal(rows, newComposer, null);
    }

    internal static string Pct(int wrong, int total)
    {
        return total == 0 ? "-" : (100.0 * wrong / total).ToString("0.000", CultureInfo.InvariantCulture) + "%";
    }

    internal static void PrintTable(TextWriter w, string halfName, string dataHash12, string sourceLabel, Counts on, Counts plain)
    {
        w.WriteLine("set {0}, {1} half, {2} lines, data {3}, source {4}",
            SetName, halfName, on.TotalLines, dataHash12, sourceLabel);
        w.WriteLine("{0,-7} {1,6} {2,8} {3,7} {4,8}   {5,11}   {6}",
            "kind", "lines", "words", "wrong", "pct", "plain Telex", "inserted wrong/all");
        for (int k = 0; k < Kinds.Length; k++)
        {
            string ins = on.KindInsertedTotal[k] > 0
                ? string.Format(CultureInfo.InvariantCulture, "{0} / {1}", on.KindInsertedWrong[k], on.KindInsertedTotal[k])
                : "-";
            w.WriteLine("{0,-7} {1,6} {2,8} {3,7} {4,8}   {5,11}   {6}",
                Kinds[k], on.KindLines[k], on.KindWords[k], on.KindWrong[k],
                Pct(on.KindWrong[k], on.KindWords[k]),
                Pct(plain.KindWrong[k], plain.KindWords[k]),
                ins);
        }
        string insAll = on.TotalInsertedTotal > 0
            ? string.Format(CultureInfo.InvariantCulture, "{0} / {1}", on.TotalInsertedWrong, on.TotalInsertedTotal)
            : "-";
        w.WriteLine("{0,-7} {1,6} {2,8} {3,7} {4,8}   {5,11}   {6}",
            "all", on.TotalLines, on.TotalWords, on.TotalWrong,
            Pct(on.TotalWrong, on.TotalWords),
            Pct(plain.TotalWrong, plain.TotalWords),
            insAll);
        w.WriteLine("by group: marked {0} / {1}   Telex would change {2} / {3}   Telex leaves alone {4} / {5}   no letters {6} / {7}",
            on.GroupWrong[PublicText.Marked], on.GroupTotal[PublicText.Marked],
            on.GroupWrong[PublicText.AtRisk], on.GroupTotal[PublicText.AtRisk],
            on.GroupWrong[PublicText.Safe], on.GroupTotal[PublicText.Safe],
            on.GroupWrong[PublicText.NoLetters], on.GroupTotal[PublicText.NoLetters]);
        w.WriteLine("not in the headline: {0} words whose marks these keys do not give", on.EngineOtherWords);
        w.WriteLine("lines counted all wrong: {0} word count changed, {1} edit past the start", on.MisalignedLines, on.BrokenLines);
        w.WriteLine("inserted, words never in tuning: {0} / {1}", on.InsertedUnseenWrong, on.InsertedUnseenTotal);
    }

    static void PrintErrors(TextWriter w, Detail detail, int top, bool examples)
    {
        foreach (var e in detail.Errors.OrderByDescending(x => x.Value).ThenBy(x => x.Key, StringComparer.Ordinal).Take(top))
        {
            w.WriteLine("  {0,5}  {1}   [{2}]", e.Value, e.Key, ShortGroupNames[detail.ErrorGroup[e.Key]]);
            if (examples)
            {
                List<string> ex;
                if (detail.Examples.TryGetValue(e.Key, out ex))
                    foreach (string line in ex)
                        w.WriteLine("           in: {0}", line);
            }
        }
    }

    static int Main(string[] args)
    {
        Console.OutputEncoding = Encoding.UTF8;
        string path = null;
        string detailPath = null;
        string sourceLabel = "src";
        for (int i = 0; i < args.Length; i++)
        {
            if (args[i] == "--detail" && i + 1 < args.Length) detailPath = args[++i];
            else if (args[i] == "--source" && i + 1 < args.Length) sourceLabel = args[++i];
            else if (args[i].StartsWith("-"))
            {
                Console.WriteLine("usage: mixed.exe [tuning.tsv] [--detail <file>] [--source <label>]");
                return 2;
            }
            else if (path == null) path = args[i];
            else
            {
                Console.WriteLine("usage: mixed.exe [tuning.tsv] [--detail <file>] [--source <label>]");
                return 2;
            }
        }
        if (path == null) path = Path.Combine("eval", "m1", "tuning.tsv");
        if (!File.Exists(path))
        {
            Console.WriteLine("file not found: " + path);
            return 2;
        }

        List<Row> rows;
        try
        {
            rows = LoadTuning(path);
        }
        catch (InvalidDataException ex)
        {
            Console.WriteLine("LoadTuning refused file: " + ex.Message);
            return 3;
        }

        LangModel model = LangModel.FromResource();
        if (model == null)
        {
            Console.WriteLine("no word tables in this exe");
            return 2;
        }

        string dataHash12 = FileSha256Hex12(path);
        var detail = new Detail();
        Counts on = ScoreInternal(rows, () => new Composer { Model = model, ShortcutsEnabled = false, AutoDetect = true }, detail);
        Counts plain = Score(rows, () => new Composer { Model = model, ShortcutsEnabled = false, AutoDetect = false });

        PrintTable(Console.Out, "tuning", dataHash12, sourceLabel, on, plain);
        Console.WriteLine("most frequent wrong words (wanted -> got):");
        PrintErrors(Console.Out, detail, 60, false);

        if (detailPath != null)
        {
            string dir = Path.GetDirectoryName(detailPath);
            if (!string.IsNullOrEmpty(dir)) Directory.CreateDirectory(dir);
            using (var dw = new StreamWriter(detailPath, false, new UTF8Encoding(false)))
            {
                PrintTable(dw, "tuning", dataHash12, sourceLabel, on, plain);
                dw.WriteLine();
                dw.WriteLine("wrong words with detection on (wanted -> got), {0} kinds:", detail.Errors.Count);
                PrintErrors(dw, detail, 100000, true);
                if (detail.NotAlignedExamples.Count > 0)
                {
                    dw.WriteLine();
                    dw.WriteLine("lines counted all wrong (first {0}):", detail.NotAlignedExamples.Count);
                    foreach (string s in detail.NotAlignedExamples) dw.WriteLine(s);
                }
            }
        }
        return 0;
    }
}
