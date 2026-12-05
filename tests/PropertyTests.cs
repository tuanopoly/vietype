// Property tests for the word logic: statements that must hold for every input, each checked on
// generated key sequences, not on a list of examples. Most of them are a bug that was fixed
// once, written as the rule it broke. The sequences come from a fixed seed, so a run that
// fails fails again the same way.
//
// The file uses only what Composer and Engine have had since v0.4.0, so it also compiles
// against an older tag. scratch\2026-12-04-properties\ has the script that does that, to show
// which property catches which old bug.
using System;
using System.Collections.Generic;
using System.IO;
using System.Reflection;
using System.Text;
using Vietype;

// One property. It counts its cases and keeps the first input that broke it.
sealed class Prop
{
    public static readonly List<Prop> All = new List<Prop>();
    public readonly string Name;
    public long Cases, Bad;
    public string First;

    public Prop(string name) { Name = name; All.Add(this); }

    public bool Ok(bool cond)
    {
        Cases++;
        if (cond) return true;
        Bad++;
        return false;
    }

    public void Note(string input) { if (First == null) First = input; }

    // A property that ran no case proves nothing, so that counts as a failure too.
    public static void Report(string what, ref int passed, ref int failed)
    {
        long cases = 0;
        foreach (Prop p in All) cases += p.Cases;
        Console.WriteLine("{0}: {1} properties, {2:N0} cases", what, All.Count, cases);
        foreach (Prop p in All)
        {
            if (p.Bad == 0 && p.Cases > 0) { passed++; continue; }
            failed++;
            if (p.Cases == 0) Console.WriteLine("FAIL property [{0}]: no case ran", p.Name);
            else Console.WriteLine("FAIL property [{0}]: {1} of {2} cases, first: {3}", p.Name, p.Bad, p.Cases, p.First);
        }
        All.Clear();
    }
}

static class PropertyTests
{
    // What the test believes is on the screen.
    sealed class Screen
    {
        char[] buf = new char[256];
        public int Len;

        public void Append(char c)
        {
            if (Len == buf.Length) Array.Resize(ref buf, Len * 2);
            buf[Len++] = c;
        }

        public void Append(string s) { foreach (char c in s) Append(c); }

        public bool EndsWith(string s, bool thenSpace)
        {
            int tail = thenSpace ? 1 : 0;
            if (Len < s.Length + tail) return false;
            if (thenSpace && buf[Len - 1] != ' ') return false;
            int at = Len - tail - s.Length;
            for (int i = 0; i < s.Length; i++) if (buf[at + i] != s[i]) return false;
            return true;
        }

        public override string ToString() { return new string(buf, 0, Len); }
    }

    static Prop noThrow, wellFormed, fence, wordOnScreen, lastOnScreen, flipShowsKeysOrWord;
    static Prop resetWipes, scanSeesBuffers, usedLikeNew;
    static Prop detectOffIsEngine, detectOffNoWordEndEdit, flipAlternates, flipNullMeansSame, flipLastAlternates;
    static Prop tableWordsCanBeTyped, upperCase, oneStroke, toneKeyOrder, numberInFront, toneAfterDrawnOut;

    static LangModel model;
    static FieldInfo fLastOut, fLastOutBuf, fLastOutLen, fLastFixable;
    static readonly List<string> viWords = new List<string>();
    static readonly List<string> enWords = new List<string>();

    public static void Run(ref int passed, ref int failed, bool deep)
    {
        noThrow = new Prop("no key sequence makes Composer throw");
        wellFormed = new Prop("every edit has a text and a Backspace count of 0 or more, and changes something");
        fence = new Prop("no edit deletes more than was typed since the last click");
        wordOnScreen = new Prop("the screen ends with the word Composer says it is typing");
        lastOnScreen = new Prop("the screen ends with the last word and a space while that word can still be changed");
        flipShowsKeysOrWord = new Prop("Shift twice on a word leaves the typed keys or their Vietnamese reading, nothing else");
        resetWipes = new Prop("after a click no buffer holds a typed letter");
        scanSeesBuffers = new Prop("the buffer scan finds the buffers of Engine and LangModel");
        usedLikeNew = new Prop("a Composer that typed other text before types the same as a new one");
        detectOffIsEngine = new Prop("with detection off, the word is what Engine makes of the keys");
        detectOffNoWordEndEdit = new Prop("with detection and shortcuts off, a word end changes nothing");
        flipAlternates = new Prop("Shift twice goes between the typed keys and their Vietnamese reading");
        flipNullMeansSame = new Prop("Shift twice does nothing only when keys and reading are the same");
        flipLastAlternates = new Prop("Shift twice after a space goes between the typed keys and what was on the screen");
        tableWordsCanBeTyped = new Prop("every Vietnamese syllable in the table can be typed in Telex and VNI, tone key last or right after its vowel");
        upperCase = new Prop("the same keys in capitals give the same word in capitals");
        oneStroke = new Prop("no keys give a word with two đ");
        toneKeyOrder = new Prop("the tone key gives the same word before, inside or after the last consonants");
        numberInFront = new Prop("digits typed in front of a table word change nothing after them");
        toneAfterDrawnOut = new Prop("a tone key after a last letter typed three or four times gives the tone it gives before them");

        Type ct = typeof(Composer);
        const BindingFlags bf = BindingFlags.Instance | BindingFlags.NonPublic;
        fLastOut = ct.GetField("lastOut", bf);
        fLastOutBuf = ct.GetField("lastOutBuf", bf);
        fLastOutLen = ct.GetField("lastOutLen", bf);
        fLastFixable = ct.GetField("lastFixable", bf);
        model = LangModel.FromResource();
        ReadWords();

        var r = new Random(20261204);
        TestSequences(r, deep);
        TestDetectOff(r, deep);
        TestFlip(r, deep);
        TestEngine(deep);
        Prop.Report("word logic", ref passed, ref failed);
    }

    static void ReadWords()
    {
        using (var fs = File.OpenRead(@"assets\lang-data.txt.gz"))
        using (var gz = new System.IO.Compression.GZipStream(fs, System.IO.Compression.CompressionMode.Decompress))
        using (var rd = new StreamReader(gz, Encoding.UTF8))
        {
            string line;
            while ((line = rd.ReadLine()) != null)
            {
                if (line.Length < 3 || line[1] != '\t') continue;
                int end = line.IndexOf('\t', 2);
                string w = end < 0 ? line.Substring(2) : line.Substring(2, end - 2);
                if (line[0] == 'v') viWords.Add(w);
                else if (line[0] == 'e' && enWords.Count < 20000) enWords.Add(w);
            }
        }
    }

    // ---- Key sequences ----
    // A sequence is a settings code and keys. Settings: method (T or V), new tone style,
    // detection, word tables, shortcuts (0 off, 1 the default list, 2 a list with odd entries).
    // Keys: letters and digits as typed, ' ' Space, '~' Enter, '`' Tab, '.' a sentence mark,
    // '\'' the apostrophe, '@' other punctuation, '<' Backspace, '^' Shift twice, '|' a click.

    static Dictionary<string, string> OddShortcuts()
    {
        var d = Features.DefaultShortcuts();
        d["long"] = new string('x', 50) + " " + new string('y', 60) + " tôi " + new string('z', 70);
        d["emo"] = "\U0001F600 cười";
        d["same"] = "same";
        d["tt"] = "tôi tên là gì";
        d["ab1"] = "a b c d";
        d["q"] = "quá";
        d["xx"] = "";
        return d;
    }

    static readonly Dictionary<string, string> defaultShortcuts = Features.DefaultShortcuts();
    static readonly Dictionary<string, string> oddShortcuts = OddShortcuts();

    static void Configure(Composer c, string cfg)
    {
        c.Method = cfg[0] == 'T' ? InputMethod.Telex : InputMethod.Vni;
        c.NewStyle = cfg[1] == '1';
        c.AutoDetect = cfg[2] == '1';
        c.Model = cfg[3] == '1' ? model : null;
        c.ShortcutsEnabled = cfg[4] != '0';
        c.Shortcuts = cfg[4] == '2' ? oddShortcuts : defaultShortcuts;
    }

    static string Fold(string keys, InputMethod method, bool newStyle)
    {
        string w = "";
        foreach (char k in keys) w = Engine.Process(w, k, method, newStyle);
        return w;
    }

    static string Show(string cfg, string keys, int at)
    {
        string k = keys.Length <= 120 ? keys : keys.Substring(0, 120) + "... (" + keys.Length + " keys)";
        return cfg + " [" + k + "] at key " + at;
    }

    static string LastOut(Composer c, out bool fixable)
    {
        fixable = (bool)fLastFixable.GetValue(c);
        if (!fixable) return null;
        if (fLastOut != null) return (string)fLastOut.GetValue(c);
        return new string((char[])fLastOutBuf.GetValue(c), 0, (int)fLastOutLen.GetValue(c));
    }

    // Types the keys and returns a hash of every edit and every word. With check set, it
    // holds each key against the properties.
    static ulong TypeKeys(Composer c, string cfg, string keys, bool check)
    {
        var screen = new Screen();
        int fenceAt = 0;                 // the screen length at the last click
        var typed = new StringBuilder(); // the keys of the word being typed
        bool clean = true;               // no Backspace inside this word
        InputMethod method = cfg[0] == 'T' ? InputMethod.Telex : InputMethod.Vni;
        bool newStyle = cfg[1] == '1';
        ulong hash = 1469598103934665603UL;
        for (int i = 0; i < keys.Length; i++)
        {
            char k = keys[i];
            Edit e = null;
            bool sent = false;
            try
            {
                if (k == ' ' || k == '~' || k == '`' || k == '.' || k == '@' || k == '\'')
                {
                    char sep = k == '~' ? '\n' : k == '`' ? '\t' : k == '@' ? '#' : k;
                    e = c.WordEnd(sep);
                    sent = true;
                }
                else if (k == '<')
                {
                    e = c.Backspace();
                    clean = false;
                    if (e == null && screen.Len > 0)
                    {
                        screen.Len--;
                        if (fenceAt > screen.Len) fenceAt = screen.Len;
                    }
                }
                else if (k == '^')
                {
                    string before = c.Word;
                    e = c.Flip();
                    if (check && e != null && before.Length > 0 && clean && typed.Length > 0)
                    {
                        string t = typed.ToString(), after = c.Word;
                        if (!flipShowsKeysOrWord.Ok(after == t || after == Fold(t, method, newStyle)))
                            flipShowsKeysOrWord.Note(Show(cfg, keys, i) + ": \"" + after + "\"");
                    }
                }
                else if (k == '|')
                {
                    c.Reset();
                    fenceAt = screen.Len;
                }
                else
                {
                    e = c.Letter(k);
                    typed.Append(k);
                    if (e == null) screen.Append(k);
                }
                if (check) noThrow.Ok(true);
            }
            catch (Exception ex)
            {
                if (check) { noThrow.Ok(false); noThrow.Note(Show(cfg, keys, i) + ": " + ex.GetType().Name + " " + ex.Message); }
                c.Reset(); // what the hook does
                fenceAt = screen.Len;
                e = null;
            }
            if (e != null)
            {
                if (check)
                {
                    if (!wellFormed.Ok(e.Text != null && e.Backspaces >= 0 && (e.Backspaces > 0 || e.Text.Length > 0)))
                        wellFormed.Note(Show(cfg, keys, i));
                    if (!fence.Ok(e.Backspaces <= screen.Len - fenceAt))
                        fence.Note(Show(cfg, keys, i) + ": " + e.Backspaces + " Backspaces, " + (screen.Len - fenceAt) + " typed");
                }
                screen.Len -= Math.Max(0, Math.Min(e.Backspaces, screen.Len));
                if (fenceAt > screen.Len) fenceAt = screen.Len;
                if (e.Text != null) screen.Append(e.Text);
                hash = Mix(hash, (ulong)e.Backspaces);
                if (e.Text != null) foreach (char ch in e.Text) hash = Mix(hash, ch);
            }
            if (sent) screen.Append(k == '~' ? '\n' : k == '`' ? '\t' : k);
            string word = c.Word;
            foreach (char ch in word) hash = Mix(hash, ch);
            hash = Mix(hash, 0xFFFF);
            if (word.Length == 0) { typed.Length = 0; clean = true; }
            if (!check) continue;
            if (word.Length > 0)
            {
                if (!wordOnScreen.Ok(screen.EndsWith(word, false)))
                    wordOnScreen.Note(Show(cfg, keys, i) + ": word \"" + word + "\"");
            }
            else
            {
                bool fixable;
                string last = LastOut(c, out fixable);
                if (fixable && last != null && !lastOnScreen.Ok(screen.EndsWith(last, true)))
                    lastOnScreen.Note(Show(cfg, keys, i) + ": last word \"" + last + "\"");
            }
        }
        return hash;
    }

    static ulong Mix(ulong h, ulong v) { return (h ^ v) * 1099511628211UL; }

    // Returns the name of a buffer that still holds something, or null. scanned gets the
    // number of buffers of Engine and LangModel it looked at.
    static string DirtyBuffer(Composer c, out int scanned)
    {
        const BindingFlags inst = BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.Public;
        const BindingFlags stat = BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.Public;
        scanned = 0;
        foreach (FieldInfo f in typeof(Composer).GetFields(inst))
        {
            object v = f.GetValue(c);
            char[] a = v as char[];
            if (a != null) { foreach (char ch in a) if (ch != '\0') return "Composer." + f.Name; }
            string s = v as string;
            if (s != null && s.Length > 0) return "Composer." + f.Name;
        }
        foreach (Type t in new[] { typeof(Engine), typeof(LangModel) })
        {
            foreach (FieldInfo f in t.GetFields(stat))
            {
                if (!f.IsDefined(typeof(ThreadStaticAttribute), false)) continue;
                object v = f.GetValue(null);
                if (v == null) continue;
                if (v is char[])
                {
                    scanned++;
                    foreach (char ch in (char[])v) if (ch != '\0') return t.Name + "." + f.Name;
                }
                else if (v is byte[])
                {
                    scanned++;
                    foreach (byte b in (byte[])v) if (b != 0) return t.Name + "." + f.Name;
                }
                else if (v is Array && v.GetType().GetElementType().IsValueType)
                {
                    scanned++;
                    object zero = Activator.CreateInstance(v.GetType().GetElementType());
                    foreach (object item in (Array)v) if (!item.Equals(zero)) return t.Name + "." + f.Name;
                }
            }
        }
        return null;
    }

    const string LowerV = "aáàảãạăắằẳẵặâấầẩẫậeéèẻẽẹêếềểễệiíìỉĩịoóòỏõọôốồổỗộơớờởỡợuúùủũụưứừửữựyýỳỷỹỵ";
    const string UpperV = "AÁÀẢÃẠĂẮẰẲẴẶÂẤẦẨẪẬEÉÈẺẼẸÊẾỀỂỄỆIÍÌỈĨỊOÓÒỎÕỌÔỐỒỔỖỘƠỚỜỞỠỢUÚÙỦŨỤƯỨỪỬỮỰYÝỲỶỸỴ";
    static readonly string[] RowBase = { "a", "a", "a", "e", "e", "i", "o", "o", "o", "u", "u", "y" };
    static readonly string[] TelexMod = { "", "w", "a", "", "e", "", "", "o", "w", "", "w", "" };
    static readonly string[] VniMod = { "", "8", "6", "", "6", "", "", "6", "7", "", "7", "" };
    const string TelexTone = " sfrxj";
    const string VniTone = " 12345";

    // The keys for a Vietnamese word, with the tone key at the end or right after its vowel.
    static string WordKeys(string w, bool telex, bool toneAtEnd)
    {
        var sb = new StringBuilder();
        char toneKey = '\0';
        foreach (char c in w)
        {
            int i = LowerV.IndexOf(c);
            bool up = false;
            if (i < 0) { i = UpperV.IndexOf(c); up = i >= 0; }
            if (i >= 0)
            {
                int row = i / 6, tone = i % 6;
                string b = RowBase[row], m = telex ? TelexMod[row] : VniMod[row];
                sb.Append(up ? b.ToUpperInvariant() : b);
                sb.Append(up ? m.ToUpperInvariant() : m);
                if (tone != 0)
                {
                    char tk = telex ? TelexTone[tone] : VniTone[tone];
                    if (toneAtEnd) toneKey = tk; else sb.Append(tk);
                }
            }
            else if (c == 'đ') sb.Append(telex ? "dd" : "d9");
            else if (c == 'Đ') sb.Append(telex ? "DD" : "D9");
            else sb.Append(c);
            // "oo" is the key for "ô", so the plain "oo" of "boong" takes a third o.
            if (telex && c == 'o' && sb.Length > 1 && sb[sb.Length - 2] == 'o') sb.Append('o');
        }
        if (toneKey != '\0') sb.Append(toneKey);
        return sb.ToString();
    }

    static string RandCfg(Random r, bool telexBias)
    {
        bool telex = telexBias ? r.Next(10) < 8 : r.Next(2) == 0;
        return (telex ? "T" : "V") + r.Next(2) + (r.Next(10) < 8 ? 1 : 0) + (r.Next(10) < 8 ? 1 : 0) + r.Next(3);
    }

    static string Soup(Random r, int len, string alphabet)
    {
        var sb = new StringBuilder(len);
        for (int i = 0; i < len; i++) sb.Append(alphabet[r.Next(alphabet.Length)]);
        return sb.ToString();
    }

    static string Rep(string s, int n)
    {
        var sb = new StringBuilder(s.Length * n);
        for (int i = 0; i < n; i++) sb.Append(s);
        return sb.ToString();
    }

    // A line of words from the tables, typed with slips: a key twice, a wrong key and a
    // Backspace, Shift twice, a click or Enter where a space belongs.
    static string Line(Random r, bool telex)
    {
        var sb = new StringBuilder();
        int words = 2 + r.Next(7);
        for (int w = 0; w < words; w++)
        {
            string k = r.Next(10) < 6
                ? WordKeys(viWords[r.Next(viWords.Count)], telex, r.Next(3) != 0)
                : enWords[r.Next(enWords.Count)];
            if (r.Next(8) == 0 && k.Length > 0) k = char.ToUpperInvariant(k[0]) + k.Substring(1);
            foreach (char c in k)
            {
                int slip = r.Next(100);
                if (slip < 3) { sb.Append(c); sb.Append('<'); sb.Append(c); }
                else if (slip < 5) { sb.Append(c); sb.Append(c); }
                else if (slip < 6) { sb.Append((char)('a' + r.Next(26))); sb.Append('<'); sb.Append(c); }
                else sb.Append(c);
            }
            int s = r.Next(100);
            if (s < 4) sb.Append(" ^");
            else if (s < 6) sb.Append("^ ");
            else if (s < 7) sb.Append('|');
            else if (s < 8) sb.Append('~');
            else if (s < 11) sb.Append('.');
            else sb.Append(' ');
        }
        return sb.ToString();
    }

    static readonly string[] FixedKeys =
    {
        "ddcdd ", "dzd ", "dzad ", "dzood ", "gifii ", "gifiii ", "dduowkj ", "hoafk ", "hoakf ",
        "ux ", "ox ", "ax ", "0xdd ", "vdd ", "10dd ", "the 0xdd ", "the vdd ", "the 10dd ", "zest ", "the zaps ",
        "zoo ", "em zoo ", "a ", "o ", "e ", "y ", "i ", "u ", "x ", "ddd ", "dddd ", "đ ",
        "tooi< ", "toool<<l ", "hiss^ ", "his ^^^", "toi ^ ^", "ko|ko ", "vn.vn ", "ko'", "isn't ", "hasn'", "Ng@123 ",
        "KO ", "Ko.", "mn ", "long ", "emo ", "same ", "tt ", "ab1 ", "q ", "xx ",
        "ddi dd ", "gdd ", "k k k k em ddi is ", "khoks ", "em khoks ", "em khosk ",
        "thuowng ", "nguowif ", "ruouwj ", "huow ", "thuow ", "khuow ", "hoaf ", "hoan ", "hoafn ",
        "DDuwowcj ", "ĐƯỢC ", "VIEETJ NAM ", "Vieetj Nam ", "tIEENGS ", "TieNgs ", "VDDV ",
        "a1a1 ", "a11 ", "toi^^^^^^ ", "^ ^ ^ ", " ^", "  ^", "toi<<<< ^", "toi |^", "toi `^", "toi ~^",
        "aw<w ", "uow<w ", "chuongw ", "nguoiwf ", "dduwowngf ", "uwow ", "UWOW "
    };

    static List<string> HardKeys(bool deep)
    {
        var list = new List<string>(FixedKeys);
        int[] sizes = deep ? new[] { 1, 2, 3, 62, 63, 64, 65, 66, 67, 100, 300, 1000 } : new[] { 1, 2, 3, 63, 64, 65, 66, 100 };
        foreach (int n in sizes)
        {
            list.Add(Rep("a", n) + " ");
            list.Add(Rep("a", n) + "^ ^^");
            list.Add(Rep("a", n) + Rep("<", n + 3) + "tooi ");
            list.Add("t" + Rep("s", n) + " ");
            list.Add("a" + Rep("s", n) + " ");
            list.Add("a" + Rep("sfrxjz", n) + " ^");
            list.Add("tieeng" + Rep("sfrxj", n) + " ");
            list.Add(Rep("d", n) + " ");
            list.Add(Rep("dd", n) + " ");
            list.Add(Rep("w", n) + " ");
            list.Add(Rep("W", n) + " ");
            list.Add(Rep("uow", n) + " ");
            list.Add("t" + Rep("aw", n) + " ");
            list.Add(Rep("Aa", n) + " ");
            list.Add(Rep("oO", n) + "^");
            list.Add(Rep("1", n) + " ");
            list.Add("a" + Rep("6", n) + " ");
            list.Add("u" + Rep("7", n) + " ");
            list.Add("d" + Rep("9", n) + " ");
            list.Add(Rep("tooi ", n));
            list.Add(Rep("toi^", n));
            list.Add(Rep("tooi^ ", n));
            list.Add(Rep("x<", n));
            list.Add(Rep("aa<", n) + " ");
            list.Add(Rep("<", n) + "a");
            list.Add(Rep("^", n) + "a^");
            list.Add(Rep("ko ", n));
            list.Add(Rep("tool", n) + " ");
            list.Add(Rep("q", n) + "u ");
            list.Add("gi" + Rep("i", n) + "f ");
        }
        return list;
    }

    static void TestSequences(Random r, bool deep)
    {
        var used = new Composer(); // one Composer for every sequence, with a click in between
        int scanned;
        Action<string, string> one = (cfg, keys) =>
        {
            var fresh = new Composer();
            Configure(fresh, cfg);
            ulong a = TypeKeys(fresh, cfg, keys, true);
            used.Reset();
            Configure(used, cfg);
            ulong b = TypeKeys(used, cfg, keys, false);
            if (!usedLikeNew.Ok(a == b)) usedLikeNew.Note(Show(cfg, keys, 0));
            fresh.Reset();
            string dirty = DirtyBuffer(fresh, out scanned);
            if (!resetWipes.Ok(dirty == null)) resetWipes.Note(Show(cfg, keys, 0) + ": " + dirty);
        };

        foreach (string keys in HardKeys(deep))
            foreach (string cfg in new[] { "T0111", "T1111", "T0101", "T0011", "T0110", "T0112", "V0111", "V1112", "V0001" })
                one(cfg, keys);

        const string telexHeavy = "aaeeoouuiiywwddsfrxjzzqtnghcmklpbv  .<^AEOWDS";
        const string vniHeavy = "aeouiyd0123456789nghtcm  .<^AEOD";
        const string everything = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 ~`.'@<^|";
        int soups = deep ? 400000 : 12000;
        for (int i = 0; i < soups; i++)
        {
            int kind = r.Next(4);
            string alphabet = kind == 0 ? telexHeavy : kind == 1 ? vniHeavy : kind == 2 ? everything : "aswdeoj<^ ";
            one(RandCfg(r, kind != 1), Soup(r, 1 + r.Next(r.Next(5) == 0 ? 300 : 40), alphabet));
        }
        int lines = deep ? 200000 : 6000;
        for (int i = 0; i < lines; i++)
        {
            string cfg = RandCfg(r, true);
            one(cfg, Line(r, cfg[0] == 'T'));
        }

        // The scan above is worth nothing when it cannot see the buffers it is about.
        var c = new Composer();
        Configure(c, "T0111");
        TypeKeys(c, "T0111", "khoong cos gif ", false);
        c.Reset();
        DirtyBuffer(c, out scanned);
        if (!scanSeesBuffers.Ok(scanned >= 2)) scanSeesBuffers.Note(scanned + " buffers found");
    }

    // ---- Composer against Engine ----

    static void TestDetectOff(Random r, bool deep)
    {
        const string letters = "aaeeoouuiiywwddsfrxjzqtnghcmklpbvAEOWDSF";
        const string digits = "aeouiyd0123456789nghtcmAEOD";
        int runs = deep ? 300000 : 15000;
        for (int i = 0; i < runs; i++)
        {
            bool telex = r.Next(3) != 0, newStyle = r.Next(2) == 0;
            InputMethod method = telex ? InputMethod.Telex : InputMethod.Vni;
            string keys = r.Next(4) == 0
                ? WordKeys(viWords[r.Next(viWords.Count)], telex, r.Next(2) == 0)
                : Soup(r, 1 + r.Next(r.Next(6) == 0 ? 64 : 12), telex ? letters : digits);
            var c = new Composer();
            c.Method = method;
            c.NewStyle = newStyle;
            c.AutoDetect = false;
            c.ShortcutsEnabled = false;
            if (r.Next(2) == 0) c.Model = model;
            string expect = "";
            bool same = true;
            foreach (char k in keys)
            {
                c.Letter(k);
                expect = Engine.Process(expect, k, method, newStyle);
                if (c.Word != expect) { same = false; break; }
            }
            if (!detectOffIsEngine.Ok(same))
                detectOffIsEngine.Note((telex ? "Telex" : "VNI") + " [" + keys + "]: \"" + c.Word + "\", Engine \"" + expect + "\"");
            if (!same) continue;
            if (!detectOffNoWordEndEdit.Ok(c.WordEnd(' ') == null))
                detectOffNoWordEndEdit.Note((telex ? "Telex" : "VNI") + " [" + keys + "]");
        }
    }

    static void TestFlip(Random r, bool deep)
    {
        const string letters = "aaeeoouuiiywwddsfrxjzqtnghcmklpbv";
        int runs = deep ? 300000 : 15000;
        for (int i = 0; i < runs; i++)
        {
            string cfg = "T" + r.Next(2) + r.Next(2) + r.Next(2) + "0";
            int kind = r.Next(3);
            string keys = kind == 0 ? WordKeys(viWords[r.Next(viWords.Count)], true, r.Next(2) == 0)
                : kind == 1 ? enWords[r.Next(enWords.Count)]
                : Soup(r, 1 + r.Next(10), letters);
            if (keys.Length == 0 || keys.Length > 60 || keys.IndexOf(' ') >= 0) continue;
            bool plain = true;
            foreach (char k in keys) if (!char.IsLetterOrDigit(k)) plain = false;
            if (!plain) continue;
            string reading = Fold(keys, InputMethod.Telex, cfg[1] == '1');
            string what = cfg + " [" + keys + "]";

            // While the word is being typed.
            var c = new Composer();
            Configure(c, cfg);
            foreach (char k in keys) c.Letter(k);
            string s0 = c.Word;
            if (c.Flip() == null)
            {
                if (!flipNullMeansSame.Ok(reading == keys && s0 == keys)) flipNullMeansSame.Note(what + ": \"" + s0 + "\"");
            }
            else
            {
                string s1 = c.Word; c.Flip();
                string s2 = c.Word; c.Flip();
                string s3 = c.Word; c.Flip();
                string s4 = c.Word;
                bool ok = s1 != s2 && (s1 == keys || s1 == reading) && (s2 == keys || s2 == reading) && s3 == s1 && s4 == s2;
                if (!flipAlternates.Ok(ok)) flipAlternates.Note(what + ": \"" + s0 + "\" \"" + s1 + "\" \"" + s2 + "\" \"" + s3 + "\" \"" + s4 + "\"");
            }

            // After the word and a space. The screen can show a third form here: "boooks"
            // shows "books", which is neither the keys nor what Engine makes of them.
            c = new Composer();
            Configure(c, cfg);
            var screen = new StringBuilder();
            foreach (char k in keys) Apply(screen, c.Letter(k), k);
            Apply(screen, c.WordEnd(' '), '\0');
            screen.Append(' ');
            string t0 = screen.ToString();
            Edit e = c.Flip();
            if (e == null) continue;
            Apply(screen, e, '\0');
            string t1 = screen.ToString(); Apply(screen, c.Flip(), '\0');
            string t2 = screen.ToString(); Apply(screen, c.Flip(), '\0');
            string t3 = screen.ToString();
            bool okLast = t1 != t0 && t2 == t0 && t3 == t1 && (t0 == keys + " " || t1 == keys + " ");
            if (!flipLastAlternates.Ok(okLast))
                flipLastAlternates.Note(what + ": \"" + t0 + "\" \"" + t1 + "\" \"" + t2 + "\" \"" + t3 + "\"");
        }
    }

    static void Apply(StringBuilder screen, Edit e, char key)
    {
        if (e == null) { if (key != '\0') screen.Append(key); return; }
        screen.Length -= Math.Min(e.Backspaces, screen.Length);
        screen.Append(e.Text);
    }

    // ---- Engine ----

    static void TestEngine(bool deep)
    {
        // The table also holds names and loan words ("web", "paris"). Those are not typed
        // with Telex rules, so only the syllables the strict check accepts count here. A word
        // is written in one of the two tone styles ("hoà" or "hòa") and must come out in it.
        // The table comes from text as people wrote it, so it has these eight words with the
        // tone on the wrong letter. Engine puts the tone where it belongs, as it should.
        var misspelt = new HashSet<string> { "tòan", "hòan", "ngòai", "đựơc", "họat", "cuả", "khỏang", "lọai" };
        foreach (string w in viWords)
        {
            if (!Engine.IsValidVietnamese(w) || misspelt.Contains(w)) continue;
            foreach (bool telex in new[] { true, false })
            {
                InputMethod method = telex ? InputMethod.Telex : InputMethod.Vni;
                foreach (bool toneAtEnd in new[] { true, false })
                {
                    string keys = WordKeys(w, telex, toneAtEnd);
                    string old = Fold(keys, method, false);
                    if (!tableWordsCanBeTyped.Ok(old == w || Fold(keys, method, true) == w))
                        tableWordsCanBeTyped.Note((telex ? "Telex" : "VNI") + " [" + keys + "] gave \"" + old + "\", not \"" + w + "\"");
                    // W3. "100" + the keys of "củ" give "100củ", in either key order.
                    string numbered = Fold("100" + keys, method, false);
                    if (!numberInFront.Ok(numbered == "100" + old))
                        numberInFront.Note((telex ? "Telex" : "VNI") + " [100" + keys + "] gave \"" + numbered + "\", not \"100" + old + "\"");
                    if (!toneAtEnd) continue;
                    // W3. "ruiiif" gives "rùiii". Only for a word with a tone whose last letter
                    // is one that people draw out and carries no mark itself.
                    char lastLetter = w[w.Length - 1];
                    string stem = keys.Substring(0, keys.Length - 1);
                    if ("iuycghkmnpt".IndexOf(lastLetter) >= 0 && Fold(stem, method, false) != old)
                        for (int more = 2; more <= 3; more++)
                        {
                            string again = new string(lastLetter, more);
                            string drawn = Fold(stem + again + keys[keys.Length - 1], method, false);
                            if (!toneAfterDrawnOut.Ok(drawn == old + again))
                                toneAfterDrawnOut.Note((telex ? "Telex" : "VNI") + " [" + stem + again + keys[keys.Length - 1] + "] gave \"" + drawn + "\", not \"" + old + again + "\"");
                        }
                    string caps = Fold(keys.ToUpperInvariant(), method, false);
                    if (!upperCase.Ok(caps == old.ToUpperInvariant()))
                        upperCase.Note((telex ? "Telex" : "VNI") + " [" + keys.ToUpperInvariant() + "] gave \"" + caps + "\"");
                }
            }
        }

        // v0.4.0 made two đ from "ddcdd". Every string of up to 5 keys (6 in a deep run)
        // from the letters that take part in that.
        foreach (bool telex in new[] { true, false })
        {
            string alphabet = telex ? "dDaoczws" : "dD9aoc1z";
            int n = alphabet.Length, maxLen = deep ? 6 : 5;
            var sb = new StringBuilder();
            for (int len = 1; len <= maxLen; len++)
            {
                int count = 1;
                for (int i = 0; i < len; i++) count *= n;
                for (int v = 0; v < count; v++)
                {
                    sb.Length = 0;
                    for (int i = 0, x = v; i < len; i++, x /= n) sb.Append(alphabet[x % n]);
                    string keys = sb.ToString();
                    string o = Fold(keys, telex ? InputMethod.Telex : InputMethod.Vni, false);
                    int strokes = 0;
                    foreach (char ch in o) if (ch == 'đ' || ch == 'Đ') strokes++;
                    if (!oneStroke.Ok(strokes <= 1)) oneStroke.Note((telex ? "Telex" : "VNI") + " [" + keys + "] gave \"" + o + "\"");
                }
            }
        }

        // v0.4.0 put the tone on the wrong letter when it came before a chat final ("hoafk").
        // Every initial, vowel group, final and tone that make a syllable or a chat spelling,
        // with the tone key at each place from the end of the vowels on.
        string[] initials = { "", "b", "c", "ch", "d", "dd", "g", "gh", "gi", "h", "k", "kh", "l", "m", "n", "ng", "ngh", "nh", "ph", "qu", "r", "s", "t", "th", "tr", "v", "x", "z", "j", "f", "w" };
        string[] vowels = { "a", "aw", "aa", "e", "ee", "i", "o", "oo", "ow", "u", "uw", "y", "ai", "ao", "au", "ay", "aau", "aay", "eo", "eeu", "ia", "ieu", "iee", "iu", "oa", "oaw", "oe", "oi", "ooi", "owi", "ua", "uaa", "ue", "uee", "ui", "uoo", "uow", "uwow", "uy", "uya", "uyee", "uwa", "uwi", "uwu", "yee", "oai", "oay", "uooi", "uowi", "uwowi", "uwowu", "uyu", "ieeu", "yeeu", "uaay" };
        string[] finals = { "c", "ch", "m", "n", "ng", "nh", "p", "t", "k", "g", "h" };
        foreach (bool newStyle in deep ? new[] { false, true } : new[] { false })
            foreach (string ini in initials)
                foreach (string vow in vowels)
                    foreach (string fin in finals)
                        foreach (char tone in "sfrxj")
                        {
                            string atEnd = Fold(ini + vow + fin + tone, InputMethod.Telex, newStyle);
                            if (!Engine.IsValidVietnamese(atEnd) && !Engine.IsChatSpelling(atEnd)) continue;
                            for (int p = 0; p < fin.Length; p++)
                            {
                                string keys = ini + vow + fin.Substring(0, p) + tone + fin.Substring(p);
                                string got = Fold(keys, InputMethod.Telex, newStyle);
                                if (!toneKeyOrder.Ok(got == atEnd))
                                    toneKeyOrder.Note("[" + keys + "] gave \"" + got + "\", [" + ini + vow + fin + tone + "] gave \"" + atEnd + "\"");
                            }
                        }
    }
}
