// Searches the numbers of the language detection on four measures at once, all typed through
// the app's Composer:
//   chat      the public comments of eval\PublicText.cs, as posted, in both key orders
//   lines     eval\sentences.txt, the 157 hand-written mixed lines
//   en traps  a word that is real in both languages after English words: the keys must stay
//   vi traps  the same word after Vietnamese words: the Vietnamese word must stay
// Build and run with eval\run-tune.cmd, which compiles this against copies of the source in
// which the numbers are fields (eval\make-tunable.py). The search uses train.csv. The last
// table repeats the best settings on dev.csv and test.csv, which the search never saw.

using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Text;
using Vietype;

static class Tune
{
    class P
    {
        public double InsVi = LangContext.DefaultInsertVi, InsEn = LangContext.DefaultInsertEn, Decay = LangContext.DefaultDecay,
            Cap = LangContext.DefaultCap, ViFloor = LangModel.ViFloor, ChatFloor = LangModel.ChatFloor, EnFloor = 1.0,
            Prior = LangContext.DefaultPriorVi, AbbrEn = Composer.AbbreviationEn, Split = Composer.SplitPenalty,
            ChatPenalty = LangModel.ChatPenalty;
        public bool Neutral = Composer.NeutralShortForms;
        public override string ToString()
        {
            return string.Format(CultureInfo.InvariantCulture, "insVi {0,-5} insEn {1,-4} decay {2,-3} cap {3,-3} viFloor {4,-4} chatFloor {5,-4} prior {6,-4} abbrEn {7,-3} neutral {8} split {9,-3} chatPenalty {10,-3}",
                InsVi, InsEn, Decay, Cap, ViFloor, ChatFloor, Prior, AbbrEn, Neutral ? 1 : 0, Split, ChatPenalty);
        }
    }

    class Line { public string Text; public string[] Want; public int[][] Groups = new int[2][]; }
    class Trap { public string Text; public int Index; public string Want; }
    class Result { public P P; public int Chat, ChatWords, Sms, SmsWords, Lines, LineWords, En, Vi; public double Score; }

    static LangModel model;

    static Composer NewComposer(P p)
    {
        LangModel.ViFloor = p.ViFloor; LangModel.ChatFloor = p.ChatFloor; LangModel.EnFloor = p.EnFloor;
        LangModel.ChatPenalty = p.ChatPenalty;
        Composer.AbbreviationEn = p.AbbrEn; Composer.NeutralShortForms = p.Neutral; Composer.SplitPenalty = p.Split;
        return new Composer { Model = model, ShortcutsEnabled = false, ctx = new LangContext(p.InsVi, p.InsEn, p.Decay, p.Prior, p.Cap) };
    }

    static List<Line> LoadChat(string path)
    {
        var lines = new List<Line>();
        List<string[]> rows = PublicText.ReadCsv(path);
        int col = Array.IndexOf(rows[0], "original");
        for (int r = 1; r < rows.Count; r++)
            if (rows[r].Length > col) lines.Add(MakeLine(rows[r][col]));
        return lines;
    }

    static Line MakeLine(string text)
    {
        var l = new Line { Text = PublicText.Clean(text) };
        l.Want = l.Text.Split(' ');
        for (int order = 0; order < 2; order++)
            l.Groups[order] = l.Want.Select(t => t.Length == 0 ? -1 : PublicText.Group(t, order)).ToArray();
        return l;
    }

    // The personal messages of the SMS Spam Collection: "ham", a tab, the message.
    static List<Line> LoadSms(string path)
    {
        var lines = new List<Line>();
        foreach (string row in File.ReadAllLines(path, Encoding.UTF8))
            if (row.StartsWith("ham	")) lines.Add(MakeLine(row.Substring(4)));
        return lines;
    }

    // Wrong words that a keyboard could have typed right, over both key orders.
    static int Chat(List<Line> lines, P p, out int words) { return Chat(lines, p, 2, out words); }

    static int Chat(List<Line> lines, P p, int orders, out int words)
    {
        int wrong = 0; words = 0;
        for (int order = 0; order < orders; order++)
            foreach (Line l in lines)
            {
                bool broken;
                string[] got = PublicText.TypeLine(l.Text, NewComposer(p), order, out broken).Split(' ');
                int[] g = l.Groups[order];
                for (int i = 0; i < g.Length; i++)
                {
                    if (g[i] < 0 || g[i] > PublicText.Marked + 3) continue; // the first four groups
                    words++;
                    if (broken || got.Length != g.Length) { wrong++; continue; }
                    if (l.Want[i] != got[i] && PublicText.Canon(l.Want[i]) != PublicText.Canon(got[i])) wrong++;
                }
            }
        return wrong;
    }

    // One line typed word by word, as eval\Eval.cs does in its P measure.
    static string[] TypeWords(string[] words, P p)
    {
        Composer c = NewComposer(p);
        var text = new StringBuilder();
        for (int i = 0; i < words.Length; i++)
        {
            string keys = PublicText.HasMarks(words[i]) ? PublicText.Keys(words[i], 0) : words[i];
            foreach (char k in keys)
            {
                Edit e = c.Letter(k);
                if (e == null) text.Append(k);
                else { text.Length -= e.Backspaces; text.Append(e.Text); }
            }
            char sep = i == words.Length - 1 ? '\n' : ' ';
            Edit end = c.WordEnd(sep);
            if (end != null) { text.Length -= end.Backspaces; text.Append(end.Text); }
            text.Append(sep);
        }
        return text.ToString().TrimEnd('\n').Split(' ');
    }

    static int Sentences(List<string[]> lines, P p, out int decisions)
    {
        int wrong = 0; decisions = 0;
        foreach (string[] words in lines)
        {
            string[] got = TypeWords(words, p);
            for (int i = 0; i < words.Length; i++)
            {
                string keys = PublicText.HasMarks(words[i]) ? PublicText.Keys(words[i], 0) : words[i];
                if (PublicText.EngineOnly(keys) == keys) continue;
                decisions++;
                if (i >= got.Length || got[i] != words[i]) wrong++;
            }
        }
        return wrong;
    }

    static int Traps(List<Trap> traps, P p)
    {
        int wrong = 0;
        foreach (Trap t in traps)
        {
            string[] got = TypeWords(t.Text.Split(' '), p);
            if (t.Index >= got.Length || got[t.Index] != t.Want) wrong++;
        }
        return wrong;
    }

    // The same lines as BuildTraps in eval\Eval.cs.
    static void BuildTraps(Dictionary<string, double> en, Dictionary<string, double> vi, List<Trap> enTraps, List<Trap> viTraps)
    {
        var pairs = new List<KeyValuePair<string, string>>();
        foreach (var kv in vi.OrderBy(x => x.Key, StringComparer.Ordinal))
        {
            if (kv.Value < 3.5 || !Engine.IsValidVietnamese(kv.Key)) continue;
            string keys = PublicText.Keys(kv.Key, 0);
            double z;
            if (keys == kv.Key || keys.Length < 3 || !en.TryGetValue(keys, out z) || z < 3.5) continue;
            if (PublicText.EngineOnly(keys) != kv.Key) continue;
            pairs.Add(new KeyValuePair<string, string>(keys, kv.Key));
        }
        string[][] enLeads = { new[] { "the", "my" }, new[] { "I like", "we have" }, new[] { "I like the", "we have two", "look at my" } };
        string[][] viLeads = { new[] { "em", "cái" }, new[] { "em thích", "anh có" }, new[] { "em thích cái", "hôm nay anh", "mình không có" } };
        for (int side = 0; side < 2; side++)
            for (int len = 0; len <= 3; len++)
            {
                string[] leads = (side == 0 ? enLeads : viLeads)[Math.Min(len, 2)];
                string tail = len < 3 ? "" : side == 0 ? " today" : " lắm";
                foreach (var pair in pairs)
                    foreach (string lead in leads)
                    {
                        string word = side == 0 ? pair.Key : pair.Value;
                        (side == 0 ? enTraps : viTraps).Add(new Trap { Text = lead + " " + word + tail, Index = lead.Split(' ').Length, Want = word });
                    }
            }
    }

    static List<Line> sms = new List<Line>();

    static Result Measure(P p, List<Line> chat, List<string[]> sentences, List<Trap> enTraps, List<Trap> viTraps)
    {
        var r = new Result { P = p };
        r.Chat = Chat(chat, p, out r.ChatWords);
        r.Sms = Chat(sms, p, 1, out r.SmsWords);
        r.Lines = Sentences(sentences, p, out r.LineWords);
        r.En = Traps(enTraps, p);
        r.Vi = Traps(viTraps, p);
        // Percent wrong on each measure. The chat text and the mixed lines are real writing and
        // count in full; the traps are templates and count a tenth.
        r.Score = 100.0 * r.Chat / r.ChatWords + 100.0 * r.Sms / Math.Max(1, r.SmsWords) + 100.0 * r.Lines / r.LineWords
            + 0.1 * (100.0 * r.En / enTraps.Count + 100.0 * r.Vi / viTraps.Count);
        return r;
    }

    static void Print(Result r, int enCount, int viCount)
    {
        Console.WriteLine("  {0}  chat {1,4}/{2} ({3:0.000}%)  sms {11,3}/{12} ({13:0.000}%)  lines {4,2}/{5}  en traps {6,3}/{7}  vi traps {8,3}/{9}  score {10:0.000}",
            r.P, r.Chat, r.ChatWords, 100.0 * r.Chat / r.ChatWords, r.Lines, r.LineWords, r.En, enCount, r.Vi, viCount, r.Score,
            r.Sms, r.SmsWords, 100.0 * r.Sms / Math.Max(1, r.SmsWords));
    }

    static double[] Arg(string[] args, string name, double[] fallback)
    {
        int i = Array.IndexOf(args, name);
        if (i < 0 || i + 1 >= args.Length) return fallback;
        return args[i + 1].Split(',').Select(x => double.Parse(x, CultureInfo.InvariantCulture)).ToArray();
    }

    static int Main(string[] args)
    {
        Console.OutputEncoding = Encoding.UTF8;
        string root = args.Length > 0 ? args[0] : ".";
        model = LangModel.FromResource();
        var en = new Dictionary<string, double>(); var vi = new Dictionary<string, double>();
        using (var gz = new GZipStream(File.OpenRead(Path.Combine(root, "assets", "lang-data.txt.gz")), CompressionMode.Decompress))
        using (var rd = new StreamReader(gz, Encoding.UTF8))
        {
            string line;
            while ((line = rd.ReadLine()) != null)
            {
                string[] f = line.Split('\t');
                if (f.Length != 3 || f[0] == "p") continue;
                (f[0] == "e" ? en : vi)[f[1]] = double.Parse(f[2], CultureInfo.InvariantCulture);
            }
        }
        string data = Path.Combine(root, "scratch", "public-text", "vilexnorm");
        List<Line> train = LoadChat(Path.Combine(data, "train.csv"));
        List<Line> held = LoadChat(Path.Combine(data, "dev.csv")); held.AddRange(LoadChat(Path.Combine(data, "test.csv")));
        int every = (int)Arg(args, "--every", new[] { 1.0 })[0];
        List<Line> search = train.Where((l, i) => i % every == 0).ToList();
        string smsPath = Path.Combine(root, "scratch", "public-text", "sms", "SMSSpamCollection.txt");
        if (File.Exists(smsPath)) sms = LoadSms(smsPath).Where((l, i) => i % every == 0).ToList();
        var sentences = new List<string[]>();
        foreach (string line in File.ReadAllLines(Path.Combine(root, "eval", "sentences.txt"), Encoding.UTF8))
        {
            string s = line.Trim();
            if (s.Length > 0 && s[0] != '#') sentences.Add(s.Split(' ').Where(x => x.Length > 0).ToArray());
        }
        var enTraps = new List<Trap>(); var viTraps = new List<Trap>();
        BuildTraps(en, vi, enTraps, viTraps);
        Console.WriteLine("{0} comments to search on, {1} held back, {2} mixed lines, {3} + {4} trap lines",
            search.Count, held.Count, sentences.Count, enTraps.Count, viTraps.Count);

        if (Array.IndexOf(args, "--show") >= 0)
        {
            // One setting, with the words that fail. Whole comments stay out of the output.
            var d = new P();
            var one = new P { InsVi = Arg(args, "--insVi", new[] { d.InsVi })[0], InsEn = Arg(args, "--insEn", new[] { d.InsEn })[0],
                Decay = Arg(args, "--decay", new[] { d.Decay })[0], Cap = Arg(args, "--cap", new[] { d.Cap })[0],
                ViFloor = Arg(args, "--viFloor", new[] { d.ViFloor })[0], ChatFloor = Arg(args, "--chatFloor", new[] { d.ChatFloor })[0],
                Prior = Arg(args, "--prior", new[] { d.Prior })[0], AbbrEn = Arg(args, "--abbrEn", new[] { d.AbbrEn })[0],
                Neutral = Arg(args, "--neutral", new[] { 1.0 })[0] != 0, Split = Arg(args, "--split", new[] { d.Split })[0],
                ChatPenalty = Arg(args, "--chatPenalty", new[] { d.ChatPenalty })[0] };
            List<Line> allChat = train.Concat(held).ToList();
            Print(Measure(one, allChat, sentences, enTraps, viTraps), enTraps.Count, viTraps.Count);
            var counts = new Dictionary<string, int>();
            foreach (Line l in allChat)
            {
                bool broken;
                string[] got = PublicText.TypeLine(l.Text, NewComposer(one), 0, out broken).Split(' ');
                for (int i = 0; i < l.Want.Length && got.Length == l.Want.Length; i++)
                {
                    int g = l.Groups[0][i];
                    if (g < 0 || g > 3 || l.Want[i] == got[i] || PublicText.Canon(l.Want[i]) == PublicText.Canon(got[i])) continue;
                    string key = PublicText.Core(l.Want[i]) + " -> " + PublicText.Core(got[i]);
                    int n; counts.TryGetValue(key, out n); counts[key] = n + 1;
                }
            }
            Console.WriteLine("chat, tone key at the end, {0} kinds of wrong word. Most frequent:", counts.Count);
            Console.WriteLine("  " + string.Join(" | ", counts.OrderByDescending(x => x.Value).ThenBy(x => x.Key, StringComparer.Ordinal).Take(170).Select(x => x.Value + " " + x.Key).ToArray()));
            var smsCounts = new Dictionary<string, int>();
            foreach (Line l in sms)
            {
                bool broken;
                string[] got = PublicText.TypeLine(l.Text, NewComposer(one), 0, out broken).Split(' ');
                for (int i = 0; i < l.Want.Length && got.Length == l.Want.Length; i++)
                {
                    int g = l.Groups[0][i];
                    if (g < 0 || g > 3 || l.Want[i] == got[i]) continue;
                    string key = PublicText.Core(l.Want[i]) + " -> " + PublicText.Core(got[i]);
                    int n; smsCounts.TryGetValue(key, out n); smsCounts[key] = n + 1;
                }
            }
            Console.WriteLine("English messages, {0} kinds of wrong word. Most frequent:", smsCounts.Count);
            Console.WriteLine("  " + string.Join(" | ", smsCounts.OrderByDescending(x => x.Value).ThenBy(x => x.Key, StringComparer.Ordinal).Take(120).Select(x => x.Value + " " + x.Key).ToArray()));
            Console.WriteLine("mixed lines:");
            foreach (string[] words in sentences)
            {
                string[] got = TypeWords(words, one);
                for (int i = 0; i < words.Length; i++)
                    if (i >= got.Length || got[i] != words[i])
                        Console.WriteLine("  {0} -> {1}   in: {2}", words[i], i < got.Length ? got[i] : "(missing)", string.Join(" ", words));
            }
            foreach (var set in new[] { enTraps, viTraps })
            {
                var bad = new Dictionary<string, int>();
                foreach (Trap t in set)
                {
                    string[] got = TypeWords(t.Text.Split(' '), one);
                    if (t.Index < got.Length && got[t.Index] == t.Want) continue;
                    int n; bad.TryGetValue(t.Want, out n); bad[t.Want] = n + 1;
                }
                Console.WriteLine("{0} traps wrong, by word: {1}", set == enTraps ? "English" : "Vietnamese",
                    string.Join(", ", bad.OrderByDescending(x => x.Value).Select(x => x.Key + " " + x.Value).ToArray()));
            }
            return 0;
        }

        var shipped = new P();
        Console.WriteLine("The numbers in the source now:");
        Print(Measure(shipped, search, sentences, enTraps, viTraps), enTraps.Count, viTraps.Count);

        var results = new List<Result>();
        var watch = System.Diagnostics.Stopwatch.StartNew();
        foreach (double insVi in Arg(args, "--insVi", new[] { 0.02 }))
            foreach (double insEn in Arg(args, "--insEn", new[] { 0.25, 0.15, 0.1, 0.07, 0.05, 0.03 }))
                foreach (double decay in Arg(args, "--decay", new[] { 0.8, 0.9 }))
                    foreach (double cap in Arg(args, "--cap", new[] { 4.5, 5.0, 5.5 }))
                        foreach (double viFloor in Arg(args, "--viFloor", new[] { 1.5, 2.0, 2.5 }))
                            foreach (double chatFloor in Arg(args, "--chatFloor", new[] { 1.0, 1.25 }))
                                foreach (double prior in Arg(args, "--prior", new[] { 0.5 }))
                                    foreach (double abbrEn in Arg(args, "--abbrEn", new[] { 3.0 }))
                                        foreach (double neutral in Arg(args, "--neutral", new[] { 1.0 }))
                                            foreach (double split in Arg(args, "--split", new[] { 2.0 }))
                                                results.Add(Measure(new P { InsVi = insVi, InsEn = insEn, Decay = decay, Cap = cap, ViFloor = viFloor,
                                                    ChatFloor = chatFloor, Prior = prior, AbbrEn = abbrEn, Neutral = neutral != 0, Split = split }, search, sentences, enTraps, viTraps));
        Console.WriteLine("{0} settings in {1:0} s. Best 25 by score:", results.Count, watch.Elapsed.TotalSeconds);
        List<Result> best = results.OrderBy(r => r.Score).Take(25).ToList();
        foreach (Result r in best) Print(r, enTraps.Count, viTraps.Count);

        Console.WriteLine("Fewest wrong chat words for each count of wrong mixed lines:");
        foreach (var g in results.GroupBy(r => r.Lines).OrderBy(g => g.Key))
            foreach (Result r in g.OrderBy(r => r.Chat).ThenBy(r => r.En + r.Vi).Take(3)) Print(r, enTraps.Count, viTraps.Count);

        Console.WriteLine("The same on the {0} comments held back, with the numbers in the source first:", held.Count);
        Print(Measure(shipped, held, sentences, enTraps, viTraps), enTraps.Count, viTraps.Count);
        foreach (Result r in best.Take(8)) Print(Measure(r.P, held, sentences, enTraps, viTraps), enTraps.Count, viTraps.Count);
        return 0;
    }
}
