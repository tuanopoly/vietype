// Types public chat text through the app's Composer and counts the words that come out
// different from what the writer wrote. Build and run with eval\run-public-text.cmd.
//
// The data is not in this repository. The .cmd file says where it comes from and where it goes.
// Each CSV has the columns "original" (the comment as its writer posted it) and "normalized"
// (the same comment in standard spelling). A file after --sms holds English text messages,
// one per line after "ham" and a tab. Each message is typed as one message: letters become
// Telex keys, punctuation becomes the same word-end calls the keyboard hook makes, and a
// character that no key types (an emoji, a letter of another alphabet) resets the Composer, as
// a click does.
//
// Two key orders are tried: the tone key at the end of the word ("nguowif"), and the tone key
// right after its vowel ("nguowfi"). "Plain Telex" is the same run with detection turned off.
//
// The console gets counts and single words. Whole comments go only to the detail file.

using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using Vietype;

static class PublicText
{
    static readonly string[] RowKeys = { "a", "aw", "aa", "e", "ee", "i", "o", "oo", "ow", "u", "uw", "y" };
    const string ToneKeys = " sfrxj";

    internal const int Marked = 0, AtRisk = 1, Safe = 2, NoLetters = 3, EngineOther = 4, OffKeyboard = 5;
    static readonly string[] GroupNames = {
        "words with marks",
        "no marks, Telex keys would change the word",
        "no marks, Telex leaves the word alone",
        "no letters (numbers, punctuation)",
        "marks that these keys do not give in plain Telex",
        "holds a character that no key types",
    };

    class Stats
    {
        public int[] Total = new int[6], Wrong = new int[6];
        public int Lines, LinesRight, Misaligned, Broken;
        public Dictionary<string, int> Errors = new Dictionary<string, int>();
        public Dictionary<string, int> ErrorGroup = new Dictionary<string, int>();
        public Dictionary<string, List<string>> Examples = new Dictionary<string, List<string>>();
        public Dictionary<string, int> RiskTotal = new Dictionary<string, int>();
        public Dictionary<string, int> RiskWrong = new Dictionary<string, int>();
        public Dictionary<string, int> EngineOtherWords = new Dictionary<string, int>();
    }

    internal static int ViIndex(char c, out bool up)
    {
        up = false;
        int i = Engine.Lower.IndexOf(c);
        if (i >= 0) return i;
        i = Engine.Upper.IndexOf(c);
        up = i >= 0;
        return i;
    }

    static bool IsAsciiLetter(char c) { return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z'); }

    internal static bool Typeable(string run)
    {
        foreach (char c in run)
        {
            bool up;
            if (!IsAsciiLetter(c) && c != 'đ' && c != 'Đ' && ViIndex(c, out up) < 0) return false;
        }
        return true;
    }

    internal static bool HasMarks(string s)
    {
        foreach (char c in s) if (c > 127) return true;
        return false;
    }

    // Telex keys for a run of letters. order 0: tone key at the end. order 1: right after its vowel.
    internal static string Keys(string run, int order)
    {
        var sb = new StringBuilder();
        int tone = 0;
        foreach (char c in run)
        {
            bool up;
            int i = ViIndex(c, out up);
            if (i >= 0)
            {
                string k = RowKeys[i / 6];
                sb.Append(up ? char.ToUpperInvariant(k[0]) + k.Substring(1) : k);
                if (i % 6 != 0)
                {
                    if (order == 1) sb.Append(ToneKeys[i % 6]); else tone = i % 6;
                }
            }
            else if (c == 'đ') sb.Append("dd");
            else if (c == 'Đ') sb.Append("Dd");
            else sb.Append(c);
        }
        if (tone != 0) sb.Append(ToneKeys[tone]);
        return sb.ToString();
    }

    internal static string EngineOnly(string keys)
    {
        string w = "";
        foreach (char k in keys) w = Engine.Process(w, k, InputMethod.Telex, false);
        return w;
    }

    // The same word whichever vowel carries the tone: "hoà" and "hòa" give one form.
    internal static string Canon(string s)
    {
        var letters = new StringBuilder(); var tones = new StringBuilder();
        foreach (char c in s)
        {
            bool up;
            int i = ViIndex(c, out up);
            if (i < 0) { letters.Append(c); continue; }
            letters.Append((up ? Engine.Upper : Engine.Lower)[i / 6 * 6]);
            if (i % 6 != 0) tones.Append((char)('0' + i % 6));
        }
        return letters + "|" + tones;
    }

    static List<string> LetterRuns(string token)
    {
        var runs = new List<string>();
        int i = 0;
        while (i < token.Length)
        {
            if (!char.IsLetter(token[i])) { i++; continue; }
            int j = i;
            while (j < token.Length && char.IsLetter(token[j])) j++;
            runs.Add(token.Substring(i, j - i));
            i = j;
        }
        return runs;
    }

    static bool OnKeyboard(char c)
    {
        return char.IsLetter(c) || (c >= '0' && c <= '9') || Sep(c) != '\0';
    }

    internal static int Group(string token, int order)
    {
        foreach (char c in token) if (!OnKeyboard(c)) return OffKeyboard;
        List<string> runs = LetterRuns(token);
        foreach (string r in runs) if (!Typeable(r)) return OffKeyboard;
        bool marked = false, risk = false;
        foreach (string r in runs)
        {
            if (HasMarks(r))
            {
                marked = true;
                if (Canon(EngineOnly(Keys(r, order))) != Canon(r)) return EngineOther;
            }
            else if (EngineOnly(r) != r) risk = true;
        }
        if (marked) return Marked;
        if (risk) return AtRisk;
        return runs.Count > 0 ? Safe : NoLetters;
    }

    // What the keyboard hook passes to Composer.WordEnd for this character on a US layout.
    internal static char Sep(char c)
    {
        if (c == ' ') return ' ';
        if (c == '\n') return '\n';
        if (c == '\t') return '\t';
        if (".,;:?!".IndexOf(c) >= 0) return '.';
        if (c == '\'') return '\'';
        if ("-=/`[]\\\"<>_+{}|~@#$%^&*()".IndexOf(c) >= 0) return '#';
        return '\0';
    }

    static void Apply(StringBuilder text, Edit e, ref bool broken)
    {
        if (e.Backspaces > text.Length) { broken = true; text.Length = 0; }
        else text.Length -= e.Backspaces;
        text.Append(e.Text);
    }

    internal static string TypeLine(string line, LangModel model, int order, bool detect, out bool broken)
    {
        return TypeLine(line, new Composer { Model = model, ShortcutsEnabled = false, AutoDetect = detect }, order, out broken);
    }

    internal static string TypeLine(string line, Composer c, int order, out bool broken)
    {
        var text = new StringBuilder();
        broken = false;
        int i = 0;
        while (i < line.Length)
        {
            char ch = line[i];
            if (char.IsLetter(ch))
            {
                int j = i;
                while (j < line.Length && char.IsLetter(line[j])) j++;
                string run = line.Substring(i, j - i);
                if (!Typeable(run)) { c.Reset(); text.Append(run); }
                else
                    foreach (char k in Keys(run, order))
                    {
                        Edit e = c.Letter(k);
                        if (e == null) text.Append(k); else Apply(text, e, ref broken);
                    }
                i = j;
                continue;
            }
            if (ch >= '0' && ch <= '9')
            {
                Edit e = c.Letter(ch);
                if (e == null) text.Append(ch); else Apply(text, e, ref broken);
            }
            else
            {
                char sep = Sep(ch);
                if (sep == '\0') c.Reset();
                else
                {
                    Edit e = c.WordEnd(sep);
                    if (e != null) Apply(text, e, ref broken);
                }
                text.Append(ch);
            }
            i++;
        }
        Edit end = c.WordEnd('\n'); // the message is sent
        if (end != null) Apply(text, end, ref broken);
        return text.ToString();
    }

    internal static string Core(string token)
    {
        int a = 0, b = token.Length;
        while (a < b && !char.IsLetterOrDigit(token[a])) a++;
        while (b > a && !char.IsLetterOrDigit(token[b - 1])) b--;
        return token.Substring(a, b - a);
    }

    static void Add(Dictionary<string, int> d, string k) { int n; d.TryGetValue(k, out n); d[k] = n + 1; }

    static void RunLine(string line, LangModel model, int order, bool detect, Stats st)
    {
        bool broken;
        string got = TypeLine(line, model, order, detect, out broken);
        st.Lines++;
        if (broken) { st.Broken++; return; }
        string[] want = line.Split(' '), have = got.Split(' ');
        if (want.Length != have.Length) { st.Misaligned++; return; }
        bool right = true;
        for (int i = 0; i < want.Length; i++)
        {
            if (want[i].Length == 0) continue;
            int g = Group(want[i], order);
            st.Total[g]++;
            bool ok = want[i] == have[i] || Canon(want[i]) == Canon(have[i]);
            string core = Core(want[i]);
            if (g == AtRisk) Add(st.RiskTotal, core.ToLowerInvariant());
            if (g == EngineOther) Add(st.EngineOtherWords, core.ToLowerInvariant());
            if (ok) continue;
            st.Wrong[g]++;
            if (g != OffKeyboard) right = false;
            if (g == AtRisk) Add(st.RiskWrong, core.ToLowerInvariant());
            string key = core + " -> " + Core(have[i]);
            Add(st.Errors, key);
            st.ErrorGroup[key] = g;
            List<string> ex;
            if (!st.Examples.TryGetValue(key, out ex)) st.Examples[key] = ex = new List<string>();
            if (ex.Count < 2) ex.Add(line);
        }
        if (right) st.LinesRight++;
    }

    // RFC 4180: quoted fields, doubled quotes, line breaks inside quotes.
    internal static List<string[]> ReadCsv(string path)
    {
        string s = File.ReadAllText(path, Encoding.UTF8);
        var rows = new List<string[]>(); var row = new List<string>(); var f = new StringBuilder();
        bool quoted = false;
        for (int i = 0; i < s.Length; i++)
        {
            char c = s[i];
            if (quoted)
            {
                if (c == '"' && i + 1 < s.Length && s[i + 1] == '"') { f.Append('"'); i++; }
                else if (c == '"') quoted = false;
                else f.Append(c);
            }
            else if (c == '"') quoted = true;
            else if (c == ',') { row.Add(f.ToString()); f.Length = 0; }
            else if (c == '\n' || c == '\r')
            {
                if (c == '\r' && i + 1 < s.Length && s[i + 1] == '\n') i++;
                row.Add(f.ToString()); f.Length = 0;
                rows.Add(row.ToArray()); row.Clear();
            }
            else f.Append(c);
        }
        if (f.Length > 0 || row.Count > 0) { row.Add(f.ToString()); rows.Add(row.ToArray()); }
        return rows;
    }

    internal static string Clean(string s)
    {
        s = s.Normalize(NormalizationForm.FormC).Replace("\r\n", " ").Replace('\n', ' ').Replace('\r', ' ').Replace('\t', ' ');
        return s.Trim();
    }

    static string Pct(int wrong, int total)
    {
        return total == 0 ? "-" : (100.0 * wrong / total).ToString("0.00") + "%";
    }

    static void Print(TextWriter w, string title, Stats on, Stats off)
    {
        w.WriteLine();
        w.WriteLine(title);
        w.WriteLine("  {0,-50} {1,9} {2,9} {3,8} {4,12} {5,8}", "group", "words", "wrong", "", "plain Telex", "");
        int t = 0, a = 0, b = 0;
        for (int g = 0; g < 6; g++)
        {
            w.WriteLine("  {0,-50} {1,9} {2,9} {3,8} {4,12} {5,8}", GroupNames[g], on.Total[g], on.Wrong[g],
                Pct(on.Wrong[g], on.Total[g]), off.Wrong[g], Pct(off.Wrong[g], off.Total[g]));
            if (g <= NoLetters) { t += on.Total[g]; a += on.Wrong[g]; b += off.Wrong[g]; }
        }
        w.WriteLine("  {0,-50} {1,9} {2,9} {3,8} {4,12} {5,8}", "first four groups together", t, a, Pct(a, t), b, Pct(b, t));
        w.WriteLine("  comments: {0}, with every word right: {1} ({2:0.0}%), plain Telex: {3} ({4:0.0}%)",
            on.Lines, on.LinesRight, 100.0 * on.LinesRight / Math.Max(1, on.Lines),
            off.LinesRight, 100.0 * off.LinesRight / Math.Max(1, off.Lines));
        if (on.Misaligned + on.Broken > 0)
            w.WriteLine("  not compared: {0} comments where the word count changed, {1} where an edit went past the start", on.Misaligned, on.Broken);
    }

    static void PrintErrors(TextWriter w, Stats st, int top, bool examples)
    {
        foreach (var e in st.Errors.OrderByDescending(x => x.Value).ThenBy(x => x.Key, StringComparer.Ordinal).Take(top))
        {
            w.WriteLine("  {0,5}  {1}   [{2}]", e.Value, e.Key, GroupNames[st.ErrorGroup[e.Key]]);
            if (examples) foreach (string ex in st.Examples[e.Key]) w.WriteLine("           in: {0}", ex);
        }
    }

    static int Main(string[] args)
    {
        Console.OutputEncoding = Encoding.UTF8;
        string detail = null, smsPath = null; var files = new List<string>();
        for (int i = 0; i < args.Length; i++)
        {
            if (args[i] == "--detail" && i + 1 < args.Length) detail = args[++i];
            else if (args[i] == "--sms" && i + 1 < args.Length) smsPath = args[++i];
            else files.Add(args[i]);
        }
        if (files.Count == 0) { Console.WriteLine("usage: public-text.exe <csv> [<csv> ...] [--detail <file>]   or   public-text.exe --line <file with one line of text per line>"); return 2; }
        LangModel model = LangModel.FromResource();
        if (model == null) { Console.WriteLine("no word tables in this exe"); return 2; }
        if (files[0] == "--line")
        {
            // Types each line of a text file and prints what comes out, for a quick look.
            foreach (string raw in File.ReadAllLines(files[1], Encoding.UTF8))
            {
                string line = Clean(raw); bool broken;
                if (line.Length == 0) continue;
                for (int order = 0; order < 2; order++)
                {
                    string got = TypeLine(line, model, order, true, out broken);
                    if (order == 0 || got != TypeLine(line, model, 0, true, out broken))
                        Console.WriteLine("{0}  {1}", got == line || Canon(got) == Canon(line) ? "ok  " : "DIFF", got);
                }
            }
            return 0;
        }

        var original = new List<string>(); var normalized = new List<string>();
        foreach (string f in files)
        {
            List<string[]> rows = ReadCsv(f);
            int co = Array.IndexOf(rows[0], "original"), cn = Array.IndexOf(rows[0], "normalized");
            if (co < 0 || cn < 0) { Console.WriteLine("{0}: no original and normalized columns", f); return 2; }
            for (int r = 1; r < rows.Count; r++)
            {
                if (rows[r].Length <= Math.Max(co, cn)) continue;
                original.Add(Clean(rows[r][co])); normalized.Add(Clean(rows[r][cn]));
            }
        }
        Console.WriteLine("{0} comments from {1} files", original.Count, files.Count);

        TextWriter dw = detail == null ? null : new StreamWriter(detail, false, new UTF8Encoding(false));
        string[] columnNames = { "As posted (the original column)", "Standard spelling (the normalized column)" };
        string[] orderNames = { "tone key at the end of the word", "tone key right after its vowel" };
        for (int col = 0; col < 2; col++)
            for (int order = 0; order < 2; order++)
            {
                var on = new Stats(); var off = new Stats();
                foreach (string line in col == 0 ? original : normalized)
                {
                    RunLine(line, model, order, true, on);
                    RunLine(line, model, order, false, off);
                }
                string title = columnNames[col] + ", " + orderNames[order];
                Print(Console.Out, title, on, off);
                if (order == 0)
                {
                    Console.WriteLine("  most frequent wrong words (wanted -> got):");
                    PrintErrors(Console.Out, on, 60, false);
                }
                if (dw != null)
                {
                    Print(dw, title, on, off);
                    dw.WriteLine("  wrong words with detection on (wanted -> got), {0} kinds:", on.Errors.Count);
                    PrintErrors(dw, on, 100000, true);
                    dw.WriteLine("  words that Telex keys would change, by count (wrong / seen):");
                    foreach (var e in on.RiskTotal.OrderByDescending(x => x.Value).Take(400))
                    {
                        int wr; on.RiskWrong.TryGetValue(e.Key, out wr);
                        dw.WriteLine("    {0,5} / {1,-5} {2}", wr, e.Value, e.Key);
                    }
                    dw.WriteLine("  marked words that these keys do not give in plain Telex, by count:");
                    foreach (var e in on.EngineOtherWords.OrderByDescending(x => x.Value).Take(200))
                        dw.WriteLine("    {0,5}  {1}", e.Value, e.Key);
                }
            }
        if (smsPath != null)
        {
            var on = new Stats(); var off = new Stats(); int count = 0;
            foreach (string row in File.ReadAllLines(smsPath, Encoding.UTF8))
            {
                if (!row.StartsWith("ham\t")) continue;
                count++;
                RunLine(Clean(row.Substring(4)), model, 0, true, on);
                RunLine(Clean(row.Substring(4)), model, 0, false, off);
            }
            string title = "English text messages (" + count + " personal messages of the SMS Spam Collection)";
            Print(Console.Out, title, on, off);
            Console.WriteLine("  most frequent wrong words (wanted -> got):");
            PrintErrors(Console.Out, on, 40, false);
            if (dw != null)
            {
                Print(dw, title, on, off);
                PrintErrors(dw, on, 100000, true);
            }
        }
        if (dw != null) dw.Dispose();
        return 0;
    }
}
