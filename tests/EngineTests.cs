// Engine and feature tests. Build and run with test.cmd. Exit code 0 means every case passed.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Text;
using System.Threading;
using Vietype;

static class EngineTests
{
    static int failed, passed;

    static string Type(string keys, InputMethod m, bool newStyle)
    {
        string word = "";
        foreach (char k in keys) word = Engine.Process(word, k, m, newStyle);
        return word;
    }

    // Types the keys and a space into a Composer with no word tables, and returns the word
    // that is then on the screen. '<' is Backspace.
    static string TypeAndEnd(string keys, InputMethod m, bool newStyle, bool autoRestore,
        bool shortcutsEnabled, IDictionary<string, string> shortcuts)
    {
        var c = new Composer();
        c.Method = m;
        c.NewStyle = newStyle;
        c.AutoDetect = autoRestore;
        c.ShortcutsEnabled = shortcutsEnabled;
        c.Shortcuts = shortcuts;
        var screen = new StringBuilder();
        foreach (char k in keys)
        {
            Edit e = k == '<' ? c.Backspace() : c.Letter(k);
            if (e != null) { screen.Length -= e.Backspaces; screen.Append(e.Text); }
            else if (k != '<') screen.Append(k);
            else if (screen.Length > 0) screen.Length--;
        }
        Edit end = c.WordEnd(' ');
        if (end != null) { screen.Length -= end.Backspaces; screen.Append(end.Text); }
        return screen.ToString();
    }

    static void T(string keys, string expected) { Check(keys, expected, InputMethod.Telex, false); }
    static void TN(string keys, string expected) { Check(keys, expected, InputMethod.Telex, true); }
    static void V(string keys, string expected) { Check(keys, expected, InputMethod.Vni, false); }

    static void Check(string keys, string expected, InputMethod m, bool ns)
    {
        string got = Type(keys, m, ns);
        if (got == expected) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL {0}{1} \"{2}\": got \"{3}\", expected \"{4}\"",
            m, ns ? " new-style" : "", keys, got, expected);
    }

    // The tables as the app loads them: the packed file inside the .exe, read by the app's
    // own gzip reader. Every key of the text table must come back with the same score.
    static void TestShippedTables()
    {
        LangModel bin = LangModel.FromResource();
        Assert(bin != null, "tables-load-from-the-exe");
        if (bin == null) return;
        var lines = new List<string>();
        using (var fs = File.OpenRead(@"assets\lang-data.txt.gz"))
        using (var gz = new System.IO.Compression.GZipStream(fs, System.IO.Compression.CompressionMode.Decompress))
        using (var r = new StreamReader(gz, Encoding.UTF8))
        {
            string line;
            while ((line = r.ReadLine()) != null) if (line.Length > 0) lines.Add(line);
        }
        LangModel txt;
        using (var r = new StringReader(string.Join("\n", lines.ToArray()))) txt = LangModel.Read(r);
        int en = 0, vi = 0, pairs = 0, bad = 0;
        string firstBad = null;
        foreach (string line in lines)
        {
            string[] f = line.Split('\t');
            bool ok = true;
            if (f[0] == "e")
            {
                en++;
                char[] k = f[1].ToCharArray();
                ok = bin.KnowsEn(f[1]) == txt.KnowsEn(f[1]) && bin.KnowsEn(k, k.Length) == txt.KnowsEn(f[1])
                    && bin.EmitEn(f[1]) == txt.EmitEn(f[1]) && bin.EmitEn(k, k.Length) == txt.EmitEn(f[1]);
            }
            else if (f[0] == "v")
            {
                vi++;
                char[] k = f[1].ToCharArray();
                ok = bin.ViScore(f[1]) == txt.ViScore(f[1]) && bin.ViScore(k, k.Length) == txt.ViScore(f[1]);
            }
            else if (f[0] == "p")
            {
                pairs++;
                char[] a = f[1].ToCharArray(), b = f[2].ToCharArray();
                ok = bin.IsPair(f[1], f[2]) && bin.IsPair(a, a.Length, b, b.Length)
                    && bin.IsPair(f[2], f[1]) == txt.IsPair(f[2], f[1])
                    && bin.IsPair(b, b.Length, a, a.Length) == txt.IsPair(f[2], f[1]);
            }
            if (!ok) { bad++; if (firstBad == null) firstBad = line; }
        }
        Assert(en > 90000 && vi > 10000 && pairs > 20000, "tables-hold-every-list");
        Assert(bad == 0, "tables-packed-and-text-agree (" + bad + " differ, first: " + firstBad + ")");
    }

    // The README says only the word being typed and the last word are in memory. The buffers
    // are used again and again, so a dropped word must be wiped, not only marked as empty.
    static void TestNoTypedTextStays()
    {
        LangModel model = LangModel.FromResource();
        string[] runs =
        {
            "qzvbkhuongtrangxp|ab",                  // a click
            "qzvbkhuongtrangxp |em ddi ",            // a space, a click, more words
            "qzvbkhuongtrangxp em ddi ",             // two words later, with no click
            "qzvbkhuongtrangxp<<<<<<<<<<<<<<<<<ab",  // Backspace over the whole word
            new string('y', 30) + "khuongtrang" + new string('y', 40) + "|a" // past 64 keys
        };
        foreach (bool withModel in new[] { false, true })
        {
            foreach (string run in runs)
            {
                var c = new Composer();
                if (withModel) c.Model = model;
                foreach (char k in run)
                {
                    if (k == ' ') c.WordEnd(' ');
                    else if (k == '|') c.Reset();
                    else if (k == '<') c.Backspace();
                    else c.Letter(k);
                }
                string left = FindTypedText(c, "khuong") ?? FindTypedText(c, "trang");
                Assert(left == null, "no-typed-text-stays [" + run.Substring(0, 20) + "] model " + withModel + ": " + left);
            }
        }
    }

    // Looks for text in every buffer the Composer, the Engine and the LangModel keep.
    static string FindTypedText(Composer c, string needle)
    {
        const BindingFlags inst = BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.Public;
        const BindingFlags stat = BindingFlags.Static | BindingFlags.NonPublic | BindingFlags.Public;
        var found = new List<KeyValuePair<string, object>>();
        foreach (FieldInfo f in typeof(Composer).GetFields(inst))
            found.Add(new KeyValuePair<string, object>("Composer." + f.Name, f.GetValue(c)));
        foreach (FieldInfo f in typeof(Engine).GetFields(stat))
            if (!f.IsLiteral) found.Add(new KeyValuePair<string, object>("Engine." + f.Name, f.GetValue(null)));
        foreach (FieldInfo f in typeof(LangModel).GetFields(stat))
            if (!f.IsLiteral) found.Add(new KeyValuePair<string, object>("LangModel." + f.Name, f.GetValue(null)));
        foreach (KeyValuePair<string, object> kv in found)
        {
            var sb = new StringBuilder();
            if (kv.Value is char[]) sb.Append((char[])kv.Value);
            else if (kv.Value is string) sb.Append((string)kv.Value);
            else if (kv.Value is byte[]) { foreach (byte b in (byte[])kv.Value) sb.Append((char)b); }
            else if (kv.Value is Array && kv.Value.GetType().GetElementType().Name == "VChar")
            {
                FieldInfo letter = kv.Value.GetType().GetElementType().GetField("B");
                foreach (object v in (Array)kv.Value) sb.Append((char)letter.GetValue(v));
            }
            else continue;
            if (sb.ToString().IndexOf(needle, StringComparison.Ordinal) >= 0) return kv.Key;
        }
        return null;
    }

    static void Assert(bool cond, string label)
    {
        if (cond) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL {0}", label);
    }

    static void AssertEq(string got, string expected, string label)
    {
        if (got == expected) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL {0}: got \"{1}\", expected \"{2}\"", label, got, expected);
    }

    static void TestVietnameseWordsNotRestored()
    {
        // Over 200 common real Vietnamese words covering gi, qu, ươ, uyê, oa, oe and all 6 tones.
        string[,] words = new string[,] {
            // Common words and all 6 tones
            { "ba", "ba" }, { "bas", "bá" }, { "baf", "bà" }, { "bar", "bả" }, { "bax", "bã" }, { "baj", "bạ" },
            { "ma", "ma" }, { "mas", "má" }, { "maf", "mà" }, { "mar", "mả" }, { "max", "mã" }, { "maj", "mạ" },
            { "ta", "ta" }, { "ca", "ca" }, { "nhaf", "nhà" }, { "anh", "anh" }, { "em", "em" }, { "con", "con" },
            { "banj", "bạn" }, { "tooi", "tôi" }, { "chungs", "chúng" }, { "khoong", "không" }, { "ngayf", "ngày" },
            { "cos", "có" }, { "laf", "là" }, { "cuar", "của" }, { "vaf", "và" }, { "trong", "trong" }, { "cho", "cho" },
            { "voiw", "vơi" }, { "voiws", "với" }, { "nayf", "này" }, { "ddos", "đó" }, { "ddax", "đã" }, { "sex", "sẽ" },
            { "ddang", "đang" }, { "nhuw", "như" }, { "nhuwng", "nhưng" }, { "neesu", "nếu" }, { "thif", "thì" },
            { "khi", "khi" }, { "noor", "nổ" }, { "lawms", "lắm" }, { "lamf", "làm" }, { "nois", "nói" }, { "nghe", "nghe" },
            { "thay", "thay" }, { "thaays", "thấy" }, { "bieets", "biết" }, { "hieeur", "hiểu" }, { "nghix", "nghĩ" },
            // Stopped finals (c, ch, p, t) with sac and nang
            { "hocs", "hóc" }, { "hocj", "học" }, { "ddocj", "đọc" }, { "vieets", "viết" }, { "vieetj", "việt" },
            { "sawcs", "sắc" }, { "sachs", "sách" }, { "cachs", "cách" }, { "khachs", "khách" }, { "thichs", "thích" },
            { "lichj", "lịch" }, { "ddepj", "đẹp" }, { "toots", "tốt" }, { "mootj", "một" }, { "baats", "bất" },
            { "maats", "mất" }, { "raats", "rất" }, { "ddaats", "đất" }, { "vaatj", "vật" }, { "baatj", "bật" },
            { "tawts", "tắt" }, { "mawtj", "mặt" }, { "bawts", "bắt" }, { "chawcs", "chắc" }, { "nhawcs", "nhắc" },
            { "saaps", "sấp" }, { "taapj", "tập" }, { "beeps", "bếp" }, { "kheps", "khép" }, { "gheps", "ghép" },
            // a with breve and circumflex
            { "awn", "ăn" }, { "nawm", "năm" }, { "tawng", "tăng" }, { "nawngs", "nắng" }, { "trawng", "trăng" },
            { "caanf", "cần" }, { "taam", "tâm" }, { "caay", "cây" }, { "maay", "mây" }, { "ddaay", "đây" },
            { "ddaau", "đâu" }, { "caau", "câu" }, { "laau", "lâu" }, { "saau", "sâu" }, { "xaaus", "xấu" },
            // gi words
            { "giof", "giò" }, { "gif", "gì" }, { "ginf", "gìn" }, { "gias", "giá" }, { "giaf", "già" },
            { "giair", "giải" }, { "giauf", "giàu" }, { "giaays", "giấy" }, { "giaaus", "giấu" }, { "giaanj", "giận" },
            { "gieengs", "giếng" }, { "gieets", "giết" }, { "gieeux", "giễu" }, { "gios", "gió" }, { "gioir", "giỏi" },
            { "giowr", "giở" }, { "giowis", "giới" }, { "giowf", "giờ" }, { "gioongs", "giống" }, { "giups", "giúp" },
            { "giuwax", "giữa" }, { "giuwowngf", "giường" }, { "giao", "giao" }, { "gieo", "gieo" }, { "giufm", "giùm" },
            { "giuwx", "giữ" }, { "giatj", "giạt" }, { "giawtj", "giặt" },
            // qu words
            { "qua", "qua" }, { "quas", "quá" }, { "quaf", "quà" }, { "quar", "quả" }, { "quan", "quan" },
            { "quanh", "quanh" }, { "quang", "quang" }, { "quawn", "quăn" }, { "quaan", "quân" }, { "quaanf", "quần" },
            { "quaays", "quấy" }, { "quay", "quay" }, { "que", "que" }, { "quen", "quen" }, { "quets", "quét" },
            { "quee", "quê" }, { "queen", "quên" }, { "queoj", "quẹo" }, { "quys", "quý" }, { "quyr", "quỷ" },
            { "quyx", "quỹ" }, { "quyts", "quýt" }, { "quynhf", "quỳnh" }, { "quyeenf", "quyền" }, { "quyeets", "quyết" },
            { "quow", "quơ" }, { "quoocs", "quốc" },
            // uo with horn (ươ, ươi, ươu)
            { "dduwowcj", "được" }, { "dduwowngf", "đường" }, { "nuwowcs", "nước" }, { "nguwowif", "người" },
            { "ruwowuj", "rượu" }, { "truwowcs", "trước" }, { "thuwowng", "thương" }, { "truwowngf", "trường" },
            { "buwowcs", "bước" }, { "muwowjn", "mượn" }, { "vuwowfn", "vườn" }, { "tuwowngr", "tưởng" },
            { "huwowng", "hương" }, { "luwowngj", "lượng" }, { "phuwowng", "phương" }, { "suwowng", "sương" },
            { "xuwowng", "xương" }, { "tuwowis", "tưới" }, { "cuwowif", "cười" }, { "muwowif", "mười" },
            { "duwowis", "dưới" }, { "luwowix", "lưỡi" }, { "huwowu", "hươu" },
            // uye (uyê) and uy / uya / uyu
            { "chuyeenj", "chuyện" }, { "chuyeen", "chuyên" }, { "chuyeenr", "chuyển" }, { "duyeen", "duyên" },
            { "huyeenf", "huyền" }, { "huyeenj", "huyện" }, { "khuyeen", "khuyên" }, { "khuyeenr", "khuyển" },
            { "nguyeen", "nguyên" }, { "nguyeenx", "nguyễn" }, { "tuyeenr", "tuyển" }, { "tuyeetj", "tuyệt" },
            { "thuyeenf", "thuyền" }, { "truyeenf", "truyền" }, { "truyeenj", "truyện" }, { "xuyeen", "xuyên" },
            { "thuys", "thúy" }, { "thuyr", "thủy" }, { "khuya", "khuya" }, { "khuyur", "khuỷu" }, { "huynh", "huynh" },
            // oa, oă, oai, oay, oe, oeo
            { "hoa", "hoa" }, { "hoaf", "hòa" }, { "hoas", "hóa" }, { "hoafn", "hoàn" }, { "hoangf", "hoàng" },
            { "hoatj", "hoạt" }, { "hoawcj", "hoặc" }, { "xoawn", "xoăn" }, { "toans", "toán" }, { "khoarng", "khoảng" },
            { "ngoaij", "ngoại" }, { "ngoaif", "ngoài" }, { "xoay", "xoay" }, { "doanh", "doanh" }, { "hoachj", "hoạch" },
            { "khoer", "khỏe" }, { "khoe", "khoe" }, { "nhoef", "nhòe" }, { "xoef", "xòe" }, { "loetj", "loẹt" },
            { "ngoeooj", "ngoẹo" },
            // Other rich clusters (iê, ia, iêu, yê, yêu, uô, uôi, ua, ưa, uâ, uê, uây, êu, ưu, ưi, oo, gh, ngh)
            { "tieengs", "tiếng" }, { "tieenf", "tiền" }, { "ddieemr", "điểm" }, { "ddieenj", "điện" },
            { "nghieeng", "nghiêng" }, { "nghiax", "nghĩa" }, { "ngheef", "nghề" }, { "ghees", "ghế" },
            { "nhieeuf", "nhiều" }, { "yeen", "yên" }, { "yeeu", "yêu" }, { "muoons", "muốn" }, { "buoonf", "buồn" },
            { "cuoocj", "cuộc" }, { "buooir", "buổi" }, { "cuoois", "cuối" }, { "mua", "mua" }, { "muwa", "mưa" },
            { "cuwar", "cửa" }, { "tuaanf", "tuần" }, { "xuaan", "xuân" }, { "thuee", "thuê" }, { "hueej", "huệ" },
            { "khueechs", "khuếch" }, { "khuaays", "khuấy" }, { "keeu", "kêu" }, { "cuwus", "cứu" }, { "guwir", "gửi" },
            { "xooong", "xoong" }, { "booong", "boong" }, { "kerng", "kẻng" }, { "huwfm", "hừm" }, { "uwf", "ừ" },
            { "owr", "ở" }, { "eesch", "ếch" }, { "mowis", "mới" }
        };

        int count = 0;
        for (int i = 0; i < words.GetLength(0); i++)
        {
            string raw = words[i, 0];
            string expected = words[i, 1];
            count++;
            string composed = Type(raw, InputMethod.Telex, false);
            AssertEq(composed, expected, "vi-type " + raw);
            Assert(Engine.IsValidVietnamese(composed), "vi-valid \"" + composed + "\" (from " + raw + ")");
            AssertEq(TypeAndEnd(raw, InputMethod.Telex, false, true, false, null), expected, "vi-no-restore " + raw);
        }
        // Also verify new-style tone words are accepted.
        string[] newStyleInputs = { "hoaf", "thuys", "khoer", "hoafn", "muaf" };
        foreach (string raw in newStyleInputs)
        {
            string composed = Type(raw, InputMethod.Telex, true);
            Assert(Engine.IsValidVietnamese(composed), "vi-valid-ns \"" + composed + "\"");
        }
        Assert(count >= 150, "vi-word-count >= 150 (was " + count + ")");
    }

    static void TestEnglishRestoreAndLimits()
    {
        // English words that Telex alters into invalid Vietnamese and must restore to raw keys.
        string[] mustRestore = {
            "windows", "Windows", "WINDOWS", "tests", "user", "use", "yes",
            "root", "boot", "loop", "keep", "deep", "meet",
            "left", "soft", "sort", "part", "port", "next", "text", "diff",
            "raw", "saw", "law", "data", "saas",
            "two", "wow", "wows", "sworn", "work", "world", "word", "with", "what", "where", "when",
            "case", "base", "guest", "gets", "genes", "queue", "chief", "piece", "dies", "lies", "ties",
            "book", "good", "tool", "cool", "need", "boss", "pass", "less", "miss"
        };
        foreach (string raw in mustRestore)
        {
            string composed = Type(raw, InputMethod.Telex, false);
            Assert(composed != raw, "en-altered \"" + raw + "\"");
            Assert(!Engine.IsValidVietnamese(composed), "en-invalid \"" + composed + "\" (from " + raw + ")");
            string end = TypeAndEnd(raw, InputMethod.Telex, false, true, false, null);
            AssertEq(end, raw, "en-restore \"" + raw + "\"");
        }

        // Known limits: English words whose Telex output is a valid Vietnamese syllable stay changed.
        string[,] knownLimits = new string[,] {
            { "test", "tét" },
            { "mix", "mĩ" },
            { "host", "hót" },
            { "list", "lít" },
            { "now", "nơ" },
            { "how", "hơ" },
            { "moon", "môn" },
            { "hair", "hải" }
        };
        for (int i = 0; i < knownLimits.GetLength(0); i++)
        {
            string raw = knownLimits[i, 0];
            string expected = knownLimits[i, 1];
            string end = TypeAndEnd(raw, InputMethod.Telex, false, true, false, null);
            AssertEq(end, expected, "en-limit \"" + raw + "\"");
        }

        // Auto-restore off leaves invalid composed word alone.
        AssertEq(TypeAndEnd("windows", InputMethod.Telex, false, false, false, null), "ưindows", "restore-off windows");
        AssertEq(TypeAndEnd("tests", InputMethod.Telex, false, false, false, null), "tets", "restore-off tests");

        // Backspace in a word that shows its typed keys takes one key off and changes nothing else.
        AssertEq(TypeAndEnd("windows<", InputMethod.Telex, false, true, false, null), "window", "backspace-keeps-the-typed-keys");

        // Direct validator edge cases.
        Assert(Engine.IsValidVietnamese("thuở"), "valid thuở");
        Assert(Engine.IsValidVietnamese("huơ"), "valid huơ");
        Assert(Engine.IsValidVietnamese("boong"), "valid boong");
        Assert(Engine.IsValidVietnamese("bếp"), "valid bếp");
        Assert(!Engine.IsValidVietnamese("bêp"), "invalid bêp (tone 0 + p)");
        Assert(!Engine.IsValidVietnamese("bép".Replace('é', 'è')), "invalid bèp (tone 2 + p)");
        Assert(!Engine.IsValidVietnamese("ă"), "invalid bare ă");
        Assert(!Engine.IsValidVietnamese("â"), "invalid bare â");
        Assert(!Engine.IsValidVietnamese("úe"), "invalid bare ue without q");
        Assert(Engine.IsValidVietnamese("que"), "valid que after q");
        Assert(Engine.IsValidVietnamese("huệ"), "valid huệ (uê)");
        Assert(!Engine.IsValidVietnamese("đ"), "invalid consonant-only đ");
        Assert(!Engine.IsValidVietnamese("gét"), "invalid g before e");
        Assert(!Engine.IsValidVietnamese("ghá"), "invalid gh before a");
    }

    static void TestShortcutsAndWordEndKeys()
    {
        Dictionary<string, string> defaults = Features.DefaultShortcuts();
        Assert(defaults.Count == 6, "default-shortcuts-count");
        foreach (string k in defaults.Keys)
            Assert(k.Length >= 2, "no-single-letter-default " + k);

        AssertEq(TypeAndEnd("ko", InputMethod.Telex, false, true, true, defaults), "không", "shortcut ko");
        AssertEq(TypeAndEnd("KO", InputMethod.Telex, false, true, true, defaults), "không", "shortcut KO");
        AssertEq(TypeAndEnd("Ko", InputMethod.Telex, false, true, true, defaults), "không", "shortcut Ko");
        AssertEq(TypeAndEnd("dc", InputMethod.Telex, false, true, true, defaults), "được", "shortcut dc");
        AssertEq(TypeAndEnd("vn", InputMethod.Telex, false, true, true, defaults), "Việt Nam", "shortcut vn");
        AssertEq(TypeAndEnd("ng", InputMethod.Telex, false, true, true, defaults), "người", "shortcut ng");
        AssertEq(TypeAndEnd("bn", InputMethod.Telex, false, true, true, defaults), "bạn", "shortcut bn");
        AssertEq(TypeAndEnd("mn", InputMethod.Telex, false, true, true, defaults), "mọi người", "shortcut mn");

        // Shortcuts disabled does not expand.
        AssertEq(TypeAndEnd("ko", InputMethod.Telex, false, true, false, defaults), "ko", "shortcut-disabled ko");

        // Shortcut wins over auto-restore when raw keys match.
        var custom = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase) { { "win", "Windows" } };
        AssertEq(TypeAndEnd("win", InputMethod.Telex, false, true, true, custom), "Windows", "shortcut-beats-restore");

        // After Backspace, shortcut matches the on-screen word, not a stale raw buffer.
        AssertEq(TypeAndEnd("ko<", InputMethod.Telex, false, true, true, defaults), "k", "shortcut-no-stale-raw");
        AssertEq(TypeAndEnd("koa<", InputMethod.Telex, false, true, true, defaults), "không", "shortcut-edited-word");

        // Word-end key classification.
        Assert(Features.IsWordEndKey(0x20, false), "end-space");
        Assert(Features.IsWordEndKey(0x0D, false), "end-enter");
        Assert(Features.IsWordEndKey(0x09, false), "end-tab");
        Assert(Features.IsWordEndKey(0xBE, false), "end-period");
        Assert(Features.IsWordEndKey(0xBF, true), "end-question");
        Assert(Features.IsWordEndKey(0x31, true), "end-exclamation");
        Assert(!Features.IsWordEndKey(0x31, false), "not-end-digit-1");
        Assert(!Features.IsWordEndKey(0x1B, false), "not-end-escape");
        Assert(!Features.IsWordEndKey(0x25, false), "not-end-left-arrow");

        // Only sentence marks fire a shortcut; other symbols do not.
        Assert(Features.IsSentenceMark(0xBE, false), "mark-period");
        Assert(Features.IsSentenceMark(0xBC, false), "mark-comma");
        Assert(Features.IsSentenceMark(0xBF, true), "mark-question");
        Assert(Features.IsSentenceMark(0x31, true), "mark-exclamation");
        Assert(Features.IsSentenceMark(0xBA, true), "mark-colon");
        Assert(!Features.IsSentenceMark(0x32, true), "not-mark-at");
        Assert(!Features.IsSentenceMark(0xBF, false), "not-mark-slash");
        Assert(!Features.IsSentenceMark(0xBE, true), "not-mark-greater-than");
        Assert(!Features.IsSentenceMark(0xBD, false), "not-mark-minus");

        // Shortcut text from the registry is cleaned before it can be typed.
        AssertEq(Features.CleanExpansion("cls\r\nwhoami\t\b"), "clswhoami", "clean-control-chars");
        AssertEq(Features.CleanExpansion("  Việt Nam  "), "Việt Nam", "clean-trim");
        AssertEq(Features.CleanExpansion(null), "", "clean-null");
        Assert(Features.CleanExpansion(new string('a', 5000)).Length == Features.MaxExpansion, "clean-length-cap");
        Assert(Features.IsShortcutKey("ko"), "key-ok");
        Assert(!Features.IsShortcutKey("k o"), "key-space");
        Assert(!Features.IsShortcutKey("k\no"), "key-newline");
        Assert(!Features.IsShortcutKey(""), "key-empty");
        Assert(!Features.IsShortcutKey(new string('k', 33)), "key-too-long");
    }

    static void TestPerAppLogic()
    {
        // Window filtering ignores own process and explorer taskbar/tray, keeps real apps and File Explorer.
        Assert(Features.IsIgnoredWindow("vietype.exe", "WindowsForms10.Window", "vietype.exe"), "ignore-own-exe");
        Assert(Features.IsIgnoredWindow("explorer.exe", "Shell_TrayWnd", "vietype.exe"), "ignore-taskbar");
        Assert(Features.IsIgnoredWindow("explorer.exe", "NotifyIconOverflowWindow", "vietype.exe"), "ignore-tray-overflow");
        Assert(Features.IsIgnoredWindow("explorer.exe", "TopLevelWindowForOverflowXamlIsland", "vietype.exe"), "ignore-win11-overflow");
        Assert(!Features.IsIgnoredWindow("explorer.exe", "CabinetWClass", "vietype.exe"), "keep-file-explorer");
        Assert(!Features.IsIgnoredWindow("Code.exe", "Chrome_WidgetWin_1", "vietype.exe"), "keep-code-exe");

        var tracker = new AppStateTracker();
        tracker.Load(new Dictionary<string, bool> { { "Code.exe", false } });

        // Switching to a saved app returns its saved state.
        bool? s1 = tracker.OnAppActivated("Code.exe");
        Assert(s1.HasValue && !s1.Value, "per-app-saved-code-off");

        // Switching to an unsaved app keeps current state (returns null).
        bool? s2 = tracker.OnAppActivated("Messenger.exe");
        Assert(!s2.HasValue, "per-app-unsaved-keeps-state");

        // Toggling records state for the active app (Messenger.exe).
        AssertEq(tracker.RecordToggle(true), "Messenger.exe", "per-app-record-messenger");

        // Switching back to Code.exe restores false; switching to Messenger.exe restores true.
        bool? s3 = tracker.OnAppActivated("code.exe");
        Assert(s3.HasValue && !s3.Value, "per-app-case-insensitive-code");
        bool? s4 = tracker.OnAppActivated("Messenger.exe");
        Assert(s4.HasValue && s4.Value, "per-app-restores-messenger");

        // Disabled per-app mode ignores switches and toggles.
        tracker.Enabled = false;
        Assert(!tracker.OnAppActivated("Code.exe").HasValue, "per-app-disabled-switch");
        Assert(tracker.RecordToggle(true) == null, "per-app-disabled-toggle");
    }

    sealed class TableKey
    {
        public byte[] Bytes;
        public float Score;
        public bool HasScore;
    }

    static int CompareKeys(TableKey a, TableKey b)
    {
        int n = Math.Min(a.Bytes.Length, b.Bytes.Length);
        for (int i = 0; i < n; i++) if (a.Bytes[i] != b.Bytes[i]) return a.Bytes[i] - b.Bytes[i];
        return a.Bytes.Length - b.Bytes.Length;
    }

    // Writes the keys in order, in blocks of 16. The first key of a block is whole. Each other
    // key is the number of bytes it shares with the key before it, then the rest.
    static byte[] PackKeys(List<TableKey> keys)
    {
        var pool = new MemoryStream();
        for (int i = 0; i < keys.Count; i++)
        {
            byte[] k = keys[i].Bytes;
            if (i % 16 == 0)
            {
                pool.WriteByte((byte)k.Length);
                pool.Write(k, 0, k.Length);
                continue;
            }
            byte[] before = keys[i - 1].Bytes;
            int shared = 0;
            while (shared < k.Length && shared < before.Length && k[shared] == before[shared]) shared++;
            pool.WriteByte((byte)shared);
            pool.WriteByte((byte)(k.Length - shared));
            pool.Write(k, shared, k.Length - shared);
        }
        return pool.ToArray();
    }

    // Packs a small table the way scripts\pack-lang-data.py packs the real one.
    static byte[] BuildBinaryTable(KeyValuePair<string, float>[] en, KeyValuePair<string, float>[] vi, string[] pairs)
    {
        var enKeys = new List<TableKey>();
        foreach (KeyValuePair<string, float> kv in en)
            enKeys.Add(new TableKey { Bytes = Encoding.UTF8.GetBytes(kv.Key), Score = kv.Value, HasScore = true });
        // A syllable that only stands in a pair is a key with no score.
        var viByText = new Dictionary<string, TableKey>();
        var viKeys = new List<TableKey>();
        foreach (KeyValuePair<string, float> kv in vi)
        {
            var k = new TableKey { Bytes = Encoding.UTF8.GetBytes(kv.Key), Score = kv.Value, HasScore = true };
            viByText[kv.Key] = k;
            viKeys.Add(k);
        }
        foreach (string pair in pairs)
            foreach (string syllable in pair.Split(' '))
                if (!viByText.ContainsKey(syllable))
                {
                    var k = new TableKey { Bytes = Encoding.UTF8.GetBytes(syllable) };
                    viByText[syllable] = k;
                    viKeys.Add(k);
                }
        enKeys.Sort(CompareKeys);
        viKeys.Sort(CompareKeys);

        var enScores = new List<float>();
        var viScores = new List<float>();
        var enIndex = new int[enKeys.Count];
        var viIndex = new int[viKeys.Count];
        for (int i = 0; i < enKeys.Count; i++)
        {
            enIndex[i] = enScores.IndexOf(enKeys[i].Score);
            if (enIndex[i] < 0) { enIndex[i] = enScores.Count; enScores.Add(enKeys[i].Score); }
        }
        for (int i = 0; i < viKeys.Count; i++)
        {
            if (!viKeys[i].HasScore) { viIndex[i] = 0xFFFF; continue; }
            viIndex[i] = viScores.IndexOf(viKeys[i].Score);
            if (viIndex[i] < 0) { viIndex[i] = viScores.Count; viScores.Add(viKeys[i].Score); }
        }

        var pairIds = new List<uint>();
        foreach (string pair in pairs)
        {
            string[] two = pair.Split(' ');
            pairIds.Add(((uint)viKeys.IndexOf(viByText[two[0]]) << 16) | (uint)viKeys.IndexOf(viByText[two[1]]));
        }
        pairIds.Sort();

        byte[] enPool = PackKeys(enKeys), viPool = PackKeys(viKeys);
        var ms = new MemoryStream();
        using (var bw = new BinaryWriter(ms, Encoding.UTF8, true))
        {
            bw.Write((byte)'V'); bw.Write((byte)'T'); bw.Write((byte)'L'); bw.Write((byte)'2');
            bw.Write(enKeys.Count);
            bw.Write(viKeys.Count);
            bw.Write(pairIds.Count);
            bw.Write(enPool.Length);
            bw.Write(viPool.Length);
            bw.Write(enScores.Count);
            bw.Write(viScores.Count);
            foreach (float f in enScores) bw.Write(f);
            foreach (float f in viScores) bw.Write(f);
            bw.Write(enPool);
            bw.Write(viPool);
            foreach (int i in enIndex) bw.Write((byte)(i & 0xFF));
            foreach (int i in enIndex) bw.Write((byte)(i >> 8));
            foreach (int i in viIndex) bw.Write((byte)(i & 0xFF));
            foreach (int i in viIndex) bw.Write((byte)(i >> 8));
            uint last = 0;
            foreach (uint id in pairIds)
            {
                uint delta = id - last;
                last = id;
                while (delta >= 0x80) { bw.Write((byte)(delta | 0x80)); delta >>= 7; }
                bw.Write((byte)delta);
            }
        }
        return ms.ToArray();
    }

    // v0.4.0: chat spelling. The words come from public social media comments (ViLexNorm).
    static void TestChatSpelling()
    {
        // "z", "dz" and "q" start a syllable
        T("zaayj", "zậy"); T("zoo", "zô"); T("zij", "zị"); T("zowis", "zới"); T("dzoo", "dzô");
        T("Zaayj", "Zậy"); T("qas", "qá"); T("quas", "quá"); V("za65y", "zậy");
        // a tone key after a chat final or vowel group
        T("khoks", "khók"); T("cugx", "cũg"); T("minkf", "mìnk"); T("mihf", "mìh"); T("goyf", "gòy");
        T("khosk", "khók"); V("khok1", "khók");
        // W3: a tone key after a last letter typed three times or more
        T("ruiiif", "rùiii"); T("owiiif", "ờiii"); T("lawmmms", "lắmmm"); T("hengggf", "hènggg");
        T("hoaiiis", "hoáiii"); T("quyyyf", "quỳyy"); T("thuyyys", "thúyyy"); TN("thuyyys", "thuýyy");
        T("nguwowiiif", "ngườiii"); T("dduwowcccj", "đượccc"); V("ruiii2", "rùiii");
        T("ruiiiff", "ruiiif"); T("ruiiifs", "rúiii"); T("ruiiifz", "ruiii");
        // twice is not enough, and a, e and o are not drawn-out letters
        T("ruiif", "ruiif"); T("henggf", "henggf"); T("apps", "apps"); T("butts", "butts");
        // W3: digits in front of a word are not part of the syllable
        T("100cur", "100củ"); T("5trieeuj", "5triệu"); T("1tyr", "1tỷ"); T("2dduwas", "2đứa");
        T("100", "100"); T("2day", "2day"); T("0xdd", "0xđ"); T("12DDoongf", "12Đồng");
        V("100cu3", "100củ"); V("2a1", "2á"); V("123", "123"); V("10d9", "10đ"); V("2025", "2025");
        // a digit inside or after the word still stops Telex
        T("cu1r", "cu1r"); T("a1s", "a1s"); T("cur100", "củ100");
        // dd in a word with no vowel
        T("gdd", "gđ"); T("VDDV", "VĐV"); T("10dd", "10đ"); T("bdds", "bđs"); T("gddd", "gdd");
        V("gd9", "gđ"); T("dd", "đ"); T("ddd", "dd"); T("add", "add"); T("odd", "odd"); T("dad", "đa");

        // v0.4.1, from the second audit: "dz" keeps its d, and a word gets one đ
        T("dzad", "dzad"); T("dzd", "dzd"); T("dzoo", "dzô"); V("dza9", "dza9");
        T("ddcdd", "đcdd"); T("gddd", "gdd"); T("ddi", "đi"); T("dad", "đa");
        // a drawn-out "gì" keeps its tone on the first i
        T("gifii", "gìii"); T("gisii", "gíii"); T("gifiii", "gìiii"); V("gi2ii", "gìii");
        T("gieengs", "giếng"); T("gifn", "gìn"); T("giuwx", "giữ"); T("gif", "gì");
        // the tone and the horn follow a chat final in either key order
        T("hoafk", "hoàk"); T("hoakf", "hoàk"); T("khoefk", "khoèk"); T("thuysk", "thuýk");
        T("dduowkj", "đượk"); T("dduowjk", "đượk"); T("dduwowkj", "đượk"); V("d9uo7k5", "đượk");
        T("hoaf", "hòa"); T("hoafn", "hoàn"); T("thuowr", "thuở"); T("dduowcj", "được");

        string[] grows = { "ơiii", "vậyyy", "lắmmm", "hèngg", "za", "dzô", "qa", "rùiii" };
        foreach (string w in grows) Assert(Engine.CanStartVietnamese(w), "can-start " + w);
        string[] stops = { "tôl", "bôk", "khók", "cáh", "tôy", "ơiin", "bóy" };
        foreach (string w in stops) Assert(!Engine.CanStartVietnamese(w), "cannot-start " + w);

        string[] strict = { "vậy", "quá", "không" };
        foreach (string w in strict) Assert(Engine.IsValidVietnamese(w), "strict " + w);
        string[] notStrict = { "zậy", "dzô", "qá", "khók", "ơiii", "tôy" };
        foreach (string w in notStrict) Assert(!Engine.IsValidVietnamese(w), "not-strict " + w);

        string[] chat = { "zậy", "dzô", "qá", "khók", "cũg", "mìnk", "mìh", "tôy", "đou", "êi", "gòy", "ơiii", "lắmmm", "mắ", "cíu" };
        foreach (string w in chat) Assert(Engine.IsChatSpelling(w), "chat " + w);
        string[] notChat = { "", "ng", "tôl", "nhâ", "saô", "hoâ", "ưierd", "héllo" };
        foreach (string w in notChat) Assert(!Engine.IsChatSpelling(w), "not-chat " + w);

        var en = new Dictionary<string, float> { { "zoo", 4.14f }, { "legs", 4.5f } };
        var vi = new Dictionary<string, float> { { "vô", 5.6f }, { "quá", 6.1f }, { "đ", 4.54f } };
        var m = new LangModel(en, vi);
        Assert(m.EmitVi("zô") == 5.6f - LangModel.ChatPenalty, "chat-z-scores-as-v");
        Assert(m.EmitVi("dzô") == 5.6f - LangModel.ChatPenalty, "chat-dz-scores-as-v");
        Assert(m.EmitVi("qá") == 6.1f - LangModel.ChatPenalty, "chat-q-scores-as-qu");
        Assert(m.EmitVi("khók") == LangModel.ChatFloor, "chat-floor");
        Assert(m.EmitVi("pà") == LangModel.ViFloor, "strict-floor");
        Assert(m.EmitVi("đki") == LangModel.ChatFloor, "chat-stroke-first");
        Assert(m.EmitVi("nhâ") == LangModel.Invalid, "drawn-out-a-is-not-chat");
        Assert(m.EmitVi("khok") == LangModel.Invalid, "no-marks-is-not-chat");
        Assert(m.EmitVi("tôl") == LangModel.Invalid, "not-a-syllable");
        Assert(m.ViScore("đ") == 4.54f, "vi-score-known");
        Assert(m.ViScore("gđ") == LangModel.Invalid, "vi-score-unknown");
    }

    static void AssertRejectsBinary(byte[] data, string name)
    {
        try
        {
            using (var ms = new MemoryStream(data))
                LangModel.ReadBinary(ms);
            failed++;
            Console.WriteLine("FAIL {0}: expected exception on damaged binary", name);
        }
        catch (InvalidDataException)
        {
            passed++;
        }
    }

    static void TestPasswordWatch()
    {
        Assert(Features.DrawsOwnControls("Chrome_WidgetWin_1"), "own-controls-chrome");
        Assert(Features.DrawsOwnControls("Chrome_RenderWidgetHostHWND"), "own-controls-chrome-page");
        Assert(Features.DrawsOwnControls("MozillaWindowClass"), "own-controls-firefox");
        Assert(Features.DrawsOwnControls("HwndWrapper[App.exe;;0c2f]"), "own-controls-wpf");
        Assert(Features.DrawsOwnControls("ApplicationFrameWindow"), "own-controls-store-app");
        Assert(Features.DrawsOwnControls("Credential Dialog Xaml Host"), "own-controls-windows-security");
        Assert(Features.DrawsOwnControls("Qt5152QWindowIcon"), "own-controls-qt");
        Assert(!Features.DrawsOwnControls("Edit"), "own-controls-not-edit");
        Assert(!Features.DrawsOwnControls("Notepad"), "own-controls-not-notepad");
        Assert(!Features.DrawsOwnControls("WindowsForms10.EDIT.app.0.141b42a_r8_ad1"), "own-controls-not-winforms");
        Assert(!Features.DrawsOwnControls("ConsoleWindowClass"), "own-controls-not-console");
        Assert(!Features.DrawsOwnControls("QtNothing"), "own-controls-not-any-qt-name");
        Assert(!Features.DrawsOwnControls(""), "own-controls-empty");
        Assert(!Features.DrawsOwnControls(null), "own-controls-null");

        // The watch with a stand-in for the question to Windows.
        bool field = false;
        int calls = 0, delay = 0;
        using (var w = new PasswordWatch(delegate
        {
            Interlocked.Increment(ref calls);
            int d = Thread.VolatileRead(ref delay);
            if (d > 0) Thread.Sleep(d);
            return field;
        }))
        {
            Assert(!w.IsPassword(), "watch-first-answer-no");
            int asked = Thread.VolatileRead(ref calls);
            Assert(asked >= 1, "watch-first-key-asks");
            Assert(!w.IsPassword(), "watch-mid-word-no");
            Assert(!w.IsPassword(), "watch-new-word-soon-after-no");
            Assert(Thread.VolatileRead(ref calls) == asked, "watch-fresh-answer-is-not-asked-again");

            field = true;
            Assert(!w.IsPassword(), "watch-keeps-answer-while-focus-stays");
            w.FocusMoved();
            Assert(w.IsPassword(), "watch-asks-after-focus-moved");

            // The page moves the focus with no key or click: only the age of the answer tells,
            // at the start of a word and in the middle of one.
            field = false;
            Assert(w.IsPassword(), "watch-fresh-yes-holds");
            Thread.Sleep(PasswordWatch.FreshMs + 80);
            Assert(!w.IsPassword(), "watch-old-answer-is-asked-again");

            // A program that answers slowly must not hold a key back.
            w.FocusMoved();
            field = true;
            Thread.VolatileWrite(ref delay, 250);
            var sw = Stopwatch.StartNew();
            bool early = w.IsPassword();
            long waited = sw.ElapsedMilliseconds;
            Assert(!early, "watch-no-answer-yet-is-no");
            Assert(waited < 150, "watch-waits-only-briefly");
            Thread.Sleep(450);
            Assert(w.IsPassword(), "watch-late-yes-counts-for-later-keys");

            w.FocusMoved();
            sw.Restart();
            w.IsPassword();
            Assert(sw.ElapsedMilliseconds < 25, "watch-does-not-wait-after-a-slow-answer");
            Thread.Sleep(450);

            // Fast answers again: one question without a wait, then the wait is back.
            Thread.VolatileWrite(ref delay, 0);
            w.FocusMoved();
            w.IsPassword();
            Thread.Sleep(100);
            w.FocusMoved();
            Assert(w.IsPassword(), "watch-waits-again-once-answers-are-fast");
        }

        // v0.4.1: while one slow question is still out, the keys after the first do not wait.
        using (var gate = new ManualResetEventSlim(false))
        using (var w = new PasswordWatch(delegate { gate.Wait(3000); return true; }))
        {
            var sw = Stopwatch.StartNew();
            w.IsPassword();
            Assert(sw.ElapsedMilliseconds < 150, "watch-first-key-waits-only-briefly");
            long worst = 0;
            for (int i = 0; i < 6; i++)
            {
                sw.Restart();
                w.IsPassword();
                worst = Math.Max(worst, sw.ElapsedMilliseconds);
            }
            Assert(worst < 25, "watch-does-not-wait-while-a-slow-question-is-out");
            gate.Set();
            Thread.Sleep(100);
            Assert(w.IsPassword(), "watch-late-yes-counts-after-a-question-that-hung");
        }

        // v0.4.1: a "no" asked right after Tab or a click may be about the field the focus
        // was leaving, so the next key asks again. A "no" asked later holds for the word.
        bool landed = false;
        int questions = 0;
        using (var w = new PasswordWatch(delegate { Interlocked.Increment(ref questions); return landed; }))
        {
            w.FocusMoved();
            Assert(!w.IsPassword(), "watch-no-while-the-focus-is-on-its-way");
            landed = true;
            Assert(w.IsPassword(), "watch-asks-again-right-after-a-focus-move");

            landed = false;
            w.FocusMoved();
            Thread.Sleep(PasswordWatch.SettleMs + 60);
            Assert(!w.IsPassword(), "watch-no-after-the-focus-settled");
            int asked = Thread.VolatileRead(ref questions);
            landed = true;
            Assert(!w.IsPassword(), "watch-settled-no-holds-for-the-word");
            Assert(Thread.VolatileRead(ref questions) == asked, "watch-settled-no-is-not-asked-again");
        }

        // v0.4.1: which keys are worth a question. vk 0x20 Space, 0x09 Tab, 0x0D Enter, 0x08 Backspace.
        // v0.4.4: a full edit box with no selection drops new characters
        Assert(Features.BoxDropsText(3, 3, 3, 3), "box-full-no-selection");
        Assert(Features.BoxDropsText(3, 4, 0, 0), "box-over-its-limit");
        Assert(!Features.BoxDropsText(3, 2, 2, 2), "box-has-room");
        Assert(!Features.BoxDropsText(3, 3, 1, 3), "box-full-with-selection");
        Assert(!Features.BoxDropsText(0, 5, 5, 5), "box-without-limit");
        Assert(!Features.BoxDropsText(32767, 32767, 0, 0), "box-winforms-default-limit");
        Assert(!Features.BoxDropsText(30000, 30000, 7, 7), "box-win32-default-limit");
        Assert(Features.BoxDropsText(29999, 29999, 7, 7), "box-largest-small-limit");
        // v0.4.7: an edit that leaves more in the box than its limit. "tô" and the edit for
        // "l" (one Backspace, "ool") in a box for three letters.
        Assert(Features.BoxOverflows(3, 2, 0, 1, 3), "box-edit-past-the-limit");
        Assert(!Features.BoxOverflows(3, 2, 0, 1, 2), "box-edit-fills-the-box");
        Assert(!Features.BoxOverflows(3, 3, 0, 2, 2), "box-edit-keeps-the-length");
        Assert(Features.BoxOverflows(6, 6, 0, 2, 4), "box-flip-past-the-limit");
        Assert(Features.BoxOverflows(3, 3, 0, 0, 1), "box-full-and-one-more");
        Assert(!Features.BoxOverflows(3, 3, 2, 0, 1), "box-selection-makes-room");
        Assert(Features.BoxOverflows(3, 3, 1, 0, 2), "box-selection-too-small");
        Assert(!Features.BoxOverflows(0, 9, 0, 0, 5), "box-overflow-without-limit");
        Assert(!Features.BoxOverflows(30000, 30000, 0, 0, 5), "box-overflow-win32-default-limit");

        // A window of a program above this one hides its keys from the hook.
        Assert(Features.KeysHidden(0x2000, 0x3000), "keys-hidden-admin-window");
        Assert(Features.KeysHidden(0x2000, 0x4000), "keys-hidden-system-window");
        Assert(Features.KeysHidden(0x2000, 0x2010), "keys-hidden-ui-access-window");
        Assert(!Features.KeysHidden(0x2000, 0x2000), "keys-seen-normal-window");
        Assert(!Features.KeysHidden(0x2000, 0x1000), "keys-seen-low-window");
        Assert(!Features.KeysHidden(0x3000, 0x3000), "keys-seen-when-both-admin");
        Assert(!Features.KeysHidden(0x2000, 0), "keys-front-level-unknown");
        Assert(!Features.KeysHidden(0, 0x3000), "keys-own-level-unknown");
        Assert(Features.AdminNoticeDue(true, false), "admin-notice-first-time");
        Assert(!Features.AdminNoticeDue(true, true), "admin-notice-only-once");
        Assert(!Features.AdminNoticeDue(false, false), "admin-notice-not-with-vietnamese-off");
        Assert(Features.TakesMessages("RichEditD2DPT"), "messages-notepad-editor");
        Assert(Features.TakesMessages("richeditd2dpt"), "messages-class-in-any-case");
        Assert(!Features.TakesMessages("Edit"), "messages-not-plain-edit-box");
        Assert(!Features.TakesMessages("RICHEDIT50W"), "messages-not-older-rich-edit");
        Assert(!Features.TakesMessages(""), "messages-not-without-class");
        Assert(Features.SeparatesBackspaces("Photoshop"), "separate-photoshop");
        Assert(!Features.SeparatesBackspaces("Chrome_WidgetWin_1"), "filler-chrome-address-bar");
        Assert(!Features.SeparatesBackspaces("CabinetWClass"), "filler-explorer");
        Assert(!Features.SeparatesBackspaces(""), "filler-without-class");
        Assert(Features.MessageKind(0x08, false, 0, '\0') == Features.KeyAsBackspace, "message-backspace");
        Assert(Features.MessageKind(0x0D, false, 1, '\r') == Features.KeyAsEnter, "message-enter");
        Assert(Features.MessageKind(0x0D, true, 1, '\r') == Features.KeyAsEnter, "message-shift-enter");
        Assert(Features.MessageKind(0x09, false, 1, '\t') == Features.KeyAsCharacter, "message-tab");
        Assert(Features.MessageKind(0x09, true, 1, '\t') == Features.KeyAsItIs, "message-shift-tab-stays-key");
        Assert(Features.MessageKind(0x20, false, 1, ' ') == Features.KeyAsCharacter, "message-space");
        Assert(Features.MessageKind(0xBC, false, 1, ',') == Features.KeyAsCharacter, "message-comma");
        Assert(Features.MessageKind(0x25, false, 0, '\0') == Features.KeyAsItIs, "message-arrow-stays-key");
        Assert(Features.MessageKind(0x1B, false, 1, (char)0x1B) == Features.KeyAsItIs, "message-escape-stays-key");
        Assert(Features.MessageKind(0xDE, false, -1, '\0') == Features.KeyAsItIs, "message-dead-key-stays-key");
        Assert(Features.MessageKind(0xDE, false, 2, 'a') == Features.KeyAsItIs, "message-two-characters-stay-key");
        Assert(Features.AltGrAsCharacter(true, true, false, 1, '@', 'q'), "altgr-at-sign");
        Assert(Features.AltGrAsCharacter(true, true, false, 1, 'ą', 'a'), "altgr-polish-letter");
        Assert(!Features.AltGrAsCharacter(true, false, false, 1, '@', 'q'), "altgr-not-ctrl-alone");
        Assert(!Features.AltGrAsCharacter(false, true, false, 1, '@', 'q'), "altgr-not-alt-alone");
        Assert(!Features.AltGrAsCharacter(true, true, true, 1, '@', 'q'), "altgr-not-with-windows-key");
        Assert(!Features.AltGrAsCharacter(true, true, false, -1, '\0', '2'), "altgr-dead-key-stays-key");
        Assert(!Features.AltGrAsCharacter(true, true, false, 0, '\0', 'q'), "altgr-nothing-stays-key");
        Assert(!Features.AltGrAsCharacter(true, true, false, 2, 'a', 'q'), "altgr-two-characters-stay-key");
        Assert(!Features.AltGrAsCharacter(true, true, false, 1, (char)0x11, 'q'), "altgr-control-character-stays-key");
        Assert(!Features.AltGrAsCharacter(true, true, false, 1, ' ', ' '), "altgr-same-as-plain-stays-key");
        Assert(Features.AsksAboutPassword(0x41, 'a', false, 0), "asks-letter-first");
        Assert(Features.AsksAboutPassword(0x31, '1', false, 3), "asks-digit");
        Assert(!Features.AsksAboutPassword(0x20, '\0', false, 0), "asks-not-space-with-no-word");
        Assert(!Features.AsksAboutPassword(0x09, '\0', false, 0), "asks-not-tab-with-no-word");
        Assert(!Features.AsksAboutPassword(0x0D, '\0', false, 0), "asks-not-enter-with-no-word");
        Assert(!Features.AsksAboutPassword(0x08, '\0', false, 0), "asks-not-backspace-with-no-word");
        Assert(Features.AsksAboutPassword(0x20, '\0', false, 3), "asks-space-after-a-word");
        Assert(Features.AsksAboutPassword(0x08, '\0', false, 3), "asks-backspace-in-a-word");
        Assert(!Features.AsksAboutPassword(0x25, '\0', false, 3), "asks-not-arrow");

        using (var w = new PasswordWatch(delegate { throw new InvalidOperationException(); }))
        {
            Assert(!w.IsPassword(), "watch-error-is-no");
            Assert(!w.IsPassword(), "watch-error-twice-is-no");
        }

        // A question that failed leaves the answer open, so the next key asks again.
        int tries = 0;
        using (var w = new PasswordWatch(delegate
        {
            if (Interlocked.Increment(ref tries) == 1) throw new InvalidOperationException();
            return true;
        }))
        {
            Assert(!w.IsPassword(), "watch-failed-question-is-no-for-that-key");
            Assert(w.IsPassword(), "watch-failed-question-is-asked-again");
        }

        // A failed question does not wipe an answer that the same field gave before.
        int round = 0;
        using (var w = new PasswordWatch(delegate
        {
            if (Interlocked.Increment(ref round) == 2) throw new InvalidOperationException();
            return true;
        }))
        {
            Assert(w.IsPassword(), "watch-yes-before-a-failed-question");
            Thread.Sleep(PasswordWatch.FreshMs + 80);
            Assert(w.IsPassword(), "watch-yes-holds-through-a-failed-question");
        }

        var closed = new PasswordWatch(delegate { return true; });
        closed.Dispose();
        Assert(!closed.IsPassword(), "watch-closed-is-no");
    }

    static void TestLangModelBinary()
    {
        // Round-trip of a small table, including short-word cutoff, Unicode case folding,
        // 255-byte key boundary, empty/null/long inputs, non-Latin and surrogate pairs.
        string key255 = new string('z', 255);
        var en = new KeyValuePair<string, float>[] {
            new KeyValuePair<string, float>("windows", 4.5f),
            new KeyValuePair<string, float>("of", 7.4f),
            new KeyValuePair<string, float>("ij", 2.61f),
            new KeyValuePair<string, float>("a", 3.5f),
            new KeyValuePair<string, float>("\u0130stanbul", 4.25f), // İ stays U+0130 under ToLowerInvariant
            new KeyValuePair<string, float>("stra\u00DFe", 4.75f),   // ß stays ß
            new KeyValuePair<string, float>("\uD801\uDC28bc", 3.9f), // Deseret lowercase U+10428
            new KeyValuePair<string, float>(key255, 5.125f)
        };
        var vi = new KeyValuePair<string, float>[] {
            new KeyValuePair<string, float>("ti\u1EBFng", 5.8f),
            new KeyValuePair<string, float>("b\u00FAn", 3.9f),
            new KeyValuePair<string, float>("ch\u1EA3", 4.7f)
        };
        var pairs = new string[] { "b\u00FAn ch\u1EA3", "ti\u1EBFng vi\u1EC7t" };

        byte[] raw = BuildBinaryTable(en, vi, pairs);
        LangModel m;
        using (var ms = new MemoryStream(raw))
            m = LangModel.ReadBinary(ms);

        // Exact float values & case handling
        Assert(m.KnowsEn("windows"), "bin-en-exact");
        Assert(m.KnowsEn("WINDOWS"), "bin-en-upper");
        Assert(m.KnowsEn("WiNdOwS"), "bin-en-mixed");
        Assert(m.EmitEn("windows") == 4.5f + LangModel.Bias, "bin-en-score");
        Assert(m.KnowsEn("of"), "bin-en-short-above");
        Assert(m.KnowsEn("OF"), "bin-en-short-upper");
        Assert(!m.KnowsEn("ij"), "bin-en-short-below");
        Assert(m.EmitEn("ij") == LangModel.EnFloor + LangModel.Bias, "bin-en-short-below-floor");
        Assert(m.KnowsEn("a"), "bin-en-short-exact-min");
        Assert(m.KnowsEn("\u0130STANBUL"), "bin-en-dotted-I");
        Assert(!m.KnowsEn("istanbul"), "bin-en-dotted-I-not-ascii-i");
        Assert(m.KnowsEn("STRA\u00DFE"), "bin-en-eszett");
        Assert(m.EmitEn("STRA\u00DFE") == 4.75f + LangModel.Bias, "bin-en-eszett-score");
        Assert(m.KnowsEn("\uD801\uDC00BC"), "bin-en-surrogate-upper");
        Assert(m.EmitEn("\uD801\uDC00BC") == 3.9f + LangModel.Bias, "bin-en-surrogate-score");
        Assert(m.KnowsEn(key255), "bin-en-255-boundary");
        Assert(m.EmitEn(key255) == 5.125f + LangModel.Bias, "bin-en-255-score");

        // Vi & pairs
        Assert(m.EmitVi("ti\u1EBFng") == 5.8f, "bin-vi-exact");
        Assert(m.EmitVi("TI\u1EBENG") == 5.8f, "bin-vi-upper");
        Assert(m.EmitVi("nh\u00E0") == LangModel.ViFloor, "bin-vi-missing-valid");
        Assert(m.EmitVi("windows") == LangModel.Invalid, "bin-vi-invalid");
        Assert(m.IsPair("b\u00FAn", "ch\u1EA3"), "bin-pair-exact");
        Assert(m.IsPair("B\u00DAN", "CH\u1EA2"), "bin-pair-upper");
        Assert(!m.IsPair("ch\u1EA3", "b\u00FAn"), "bin-pair-wrong-order");

        // Missing, empty, null, very long, non-Latin, unpaired surrogates: never throw
        string longWord = new string('a', 500);
        string longUtf8 = new string('\u1EBF', 100); // 300 UTF-8 bytes
        Assert(!m.KnowsEn(""), "bin-empty");
        Assert(!m.KnowsEn(null), "bin-null");
        Assert(m.EmitEn(null) == LangModel.EnFloor + LangModel.Bias, "bin-emit-en-null");
        Assert(m.EmitVi(null) == LangModel.Invalid, "bin-emit-vi-null");
        Assert(m.EmitVi("") == LangModel.Invalid, "bin-emit-vi-empty");
        Assert(!m.KnowsEn(longWord), "bin-long-ascii");
        Assert(!m.KnowsEn(longUtf8), "bin-long-utf8");
        Assert(!m.KnowsEn(key255 + "z"), "bin-256-not-found");
        Assert(!m.KnowsEn("\u65E5\u672C\u8A9E"), "bin-non-latin");
        Assert(!m.KnowsEn("\uD801"), "bin-lone-high-surrogate");
        Assert(!m.KnowsEn("\uDC00"), "bin-lone-low-surrogate");
        Assert(!m.IsPair(null, "ch\u1EA3"), "bin-pair-null-1");
        Assert(!m.IsPair("b\u00FAn", null), "bin-pair-null-2");
        Assert(!m.IsPair("", "ch\u1EA3"), "bin-pair-empty");
        Assert(!m.IsPair(longWord, "ch\u1EA3"), "bin-pair-long-1");
        Assert(!m.IsPair("b\u00FAn", longWord), "bin-pair-long-2");
        Assert(!m.IsPair(longUtf8, longUtf8), "bin-pair-long-utf8");

        // Edge table sizes: 0, 1, and 2 entries must never hang on misses
        foreach (int n in new int[] { 0, 1, 2 })
        {
            var eN = new KeyValuePair<string, float>[n];
            var vN = new KeyValuePair<string, float>[n];
            var pN = new string[n];
            for (int i = 0; i < n; i++)
            {
                eN[i] = new KeyValuePair<string, float>("word" + i, 4.0f + i);
                vN[i] = new KeyValuePair<string, float>(i == 0 ? "b\u00FAn" : "ch\u1EA3", 4.0f + i);
                pN[i] = "b\u00FAn " + (i == 0 ? "ch\u1EA3" : "b\u00F2");
            }
            using (var ms = new MemoryStream(BuildBinaryTable(eN, vN, pN)))
            {
                LangModel sm = LangModel.ReadBinary(ms);
                Assert(!sm.KnowsEn("missing"), "bin-tiny-miss-en-" + n);
                Assert(sm.EmitVi("em") == LangModel.ViFloor, "bin-tiny-miss-vi-" + n);
                Assert(!sm.IsPair("em", "anh"), "bin-tiny-miss-pair-" + n);
                if (n > 0) Assert(sm.KnowsEn("word0"), "bin-tiny-hit-en-" + n);
            }
        }

        // Damaged data rejected
        AssertRejectsBinary(new byte[0], "bin-dmg-empty");
        AssertRejectsBinary(Encoding.UTF8.GetBytes("e\thello\t5.0\n"), "bin-dmg-text");
        AssertRejectsBinary(new byte[31], "bin-dmg-short-header");

        // Truncated pool / floats
        byte[] truncPool = new byte[raw.Length - 20];
        Buffer.BlockCopy(raw, 0, truncPool, 0, truncPool.Length);
        AssertRejectsBinary(truncPool, "bin-dmg-truncated");

        // Trailing garbage byte
        byte[] extra = new byte[raw.Length + 1];
        Buffer.BlockCopy(raw, 0, extra, 0, raw.Length);
        AssertRejectsBinary(extra, "bin-dmg-trailing");

        // Negative count in header
        byte[] negCount = (byte[])raw.Clone();
        negCount[4] = 0xFF; negCount[5] = 0xFF; negCount[6] = 0xFF; negCount[7] = 0xFF;
        AssertRejectsBinary(negCount, "bin-dmg-neg-count");

        // Pool length past end of data
        byte[] bigPool = (byte[])raw.Clone();
        bigPool[16] = 0xFF; bigPool[17] = 0x03; bigPool[18] = 0x00; bigPool[19] = 0x00;
        AssertRejectsBinary(bigPool, "bin-dmg-pool-past-end");

        // A score index that points past the list of scores
        byte[] badIndex = (byte[])raw.Clone();
        int enIndexAt = 32 + 4 * BitConverter.ToInt32(raw, 24) + 4 * BitConverter.ToInt32(raw, 28)
            + BitConverter.ToInt32(raw, 16) + BitConverter.ToInt32(raw, 20);
        badIndex[enIndexAt] = 0xEE;
        AssertRejectsBinary(badIndex, "bin-dmg-score-index");

        // Entry length byte exceeds pool length
        byte[] badEntryLen = BuildBinaryTable(
            new KeyValuePair<string, float>[] { new KeyValuePair<string, float>("abc", 4.0f) },
            new KeyValuePair<string, float>[0],
            new string[0]);
        badEntryLen[36] = 99; // the first key claims 99 bytes in a 4-byte pool
        AssertRejectsBinary(badEntryLen, "bin-dmg-entry-past-pool");

        // NaN score rejected
        byte[] nanScore = BuildBinaryTable(
            new KeyValuePair<string, float>[] { new KeyValuePair<string, float>("nan", float.NaN) },
            new KeyValuePair<string, float>[0],
            new string[0]);
        AssertRejectsBinary(nanScore, "bin-dmg-nan");

        // Multi-threaded lookups share no mutable state
        int threadErrs = 0;
        var threads = new Thread[4];
        for (int t = 0; t < threads.Length; t++)
        {
            int tid = t;
            threads[t] = new Thread(delegate ()
            {
                for (int i = 0; i < 2000; i++)
                {
                    if (!m.KnowsEn(tid % 2 == 0 ? "WINDOWS" : "STRA\u00DFE")) Interlocked.Increment(ref threadErrs);
                    if (m.KnowsEn("not-in-table-" + tid + "-" + i)) Interlocked.Increment(ref threadErrs);
                    if (!m.IsPair("B\u00DAN", "ch\u1EA3")) Interlocked.Increment(ref threadErrs);
                }
            });
            threads[t].Start();
        }
        for (int t = 0; t < threads.Length; t++) threads[t].Join();
        Assert(threadErrs == 0, "bin-multithreaded-lookups");
    }

    static int Main(string[] args)
    {
        Console.OutputEncoding = System.Text.Encoding.UTF8;

        if (Engine.Lower.Length != 72 || Engine.Upper.Length != 72)
        {
            Console.WriteLine("FAIL vowel tables have the wrong length");
            return 1;
        }

        // Telex, common words
        T("tieengs", "tiếng");
        T("vieetj", "việt");
        T("Vieetj", "Việt");
        T("VIEETJ", "VIỆT");
        T("nguoiwf", "người");
        T("nguwowif", "người");
        // "uơ" at the end of a syllable, "ươ" before anything else
        T("thuowr", "thuở");
        T("thuorw", "thuở");
        T("huow", "huơ");
        T("khuow", "khuơ");
        T("thuoww", "thuow");
        T("thuowng", "thương");
        T("thuwowng", "thương");
        T("duowcj", "dược");
        T("dduowcj", "được");
        T("ruowuj", "rượu");
        T("muowif", "mười");
        T("quow", "quơ");
        V("thuo73", "thuở");
        V("thuo7ng", "thương");
        T("quyuj", "quỵu");
        T("khuyur", "khuỷu");
        T("dduwowngf", "đường");
        T("Ddi", "Đi");
        T("DDi", "Đi");
        T("ddi", "đi");
        T("didf", "đì");
        T("hoaf", "hòa");
        T("thuys", "thúy");
        T("khoer", "khỏe");
        T("quas", "quá");
        T("quyeenf", "quyền");
        T("gif", "gì");
        T("giuwax", "giữa");
        T("giuwowngf", "giường");
        T("chuyeenj", "chuyện");
        T("cuar", "của");
        T("muwa", "mưa");
        T("awn", "ăn");
        T("hoawcj", "hoặc");
        T("tuaanf", "tuần");
        T("nuwowcs", "nước");
        T("ruouwj", "rượu");
        T("yeeu", "yêu");
        T("ddoongf", "đồng");
        T("khuyeenr", "khuyển");
        T("cuwus", "cứu");
        T("guwir", "gửi");
        T("ngoaif", "ngoài");
        T("khuya", "khuya");
        T("xinf", "xìn");

        // Telex, marks typed at the end of the word
        T("tiesng", "tiéng");
        T("tiesnge", "tiếng");
        T("hoafn", "hoàn");
        T("toans", "toán");
        T("nguoifw", "người");
        T("vietej", "việt");

        // Telex, undo by typing the key again
        T("aa", "â");
        T("aaa", "aa");
        T("ass", "as");
        T("asz", "a");
        T("dd", "đ");
        T("ddd", "dd");
        T("uw", "ư");
        T("uww", "w");
        T("w", "ư");
        T("W", "Ư");
        T("tw", "tư");
        T("ww", "w");
        T("www", "ww");
        T("xoong", "xông");
        T("xooong", "xoong");

        // Telex, English words left alone
        T("class", "class");
        T("string", "string");
        T("z", "z");

        // New style tone position
        TN("hoaf", "hoà");
        TN("thuys", "thuý");
        TN("khoer", "khoẻ");
        TN("hoafn", "hoàn");
        TN("quas", "quá");
        TN("mua", "mua");
        TN("muaf", "mùa");

        // VNI
        V("tie6ng1", "tiếng");
        V("vie65t", "việt");
        V("vie6t5", "việt");
        V("nguoi72", "người");
        V("d9uong72", "đường");
        V("hoa2", "hòa");
        V("a8n", "ăn");
        V("a66", "a6");
        V("u7", "ư");
        V("u77", "u7");
        V("a1", "á");
        V("a11", "a1");
        V("a10", "a");
        V("1", "1");
        V("abc1", "abc1");
        V("Vie65t", "Việt");
        V("hoa8c5", "hoặc");
        V("tua6n2", "tuần");

        // v0.2.0 features: strict validator, English auto-restore, shortcuts, per-app memory
        TestVietnameseWordsNotRestored();
        TestEnglishRestoreAndLimits();
        TestShortcutsAndWordEndKeys();
        TestPerAppLogic();
        TestLangModelBinary();
        TestPasswordWatch();
        TestChatSpelling();
        TestShippedTables();
        TestNoTypedTextStays();

        ComposerTests.Run(ref passed, ref failed);
        KnownLimitTests.Run(ref passed, ref failed);
        HookWatchTests.Run(ref passed, ref failed);
        CrashReportTests.Run(ref passed, ref failed);
        UpdateCheckTests.Run(ref passed, ref failed);
        UsageTests.Run(ref passed, ref failed);
        // "deep" runs the property tests on far more input. It takes minutes.
        bool deep = args.Length > 0 && args[0] == "deep";
        PropertyTests.Run(ref passed, ref failed, deep);
        PasswordModelTests.Run(ref passed, ref failed, deep);
        Console.WriteLine("{0} passed, {1} failed", passed, failed);
        return failed == 0 ? 0 : 1;
    }
}
