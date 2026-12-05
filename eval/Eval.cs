// Measures automatic English/Vietnamese detection on eval\sentences.txt with the real engine.
// Build and run with eval\run-eval.cmd. Methods:
//   A  v0.1: always keep the Telex result
//   B  v0.2: restore the typed keys when the result is not valid Vietnamese
//   C  B plus a word-frequency comparison (English zipf of the keys vs Vietnamese zipf of the result)
//   D  C plus language context: a two-state (EN/VI) hidden Markov model, decided at each word end
//   E  D, and the next word may also fix the previous word (one word of lookahead)
//   F  the app since v0.3.4: the whole line is English or Vietnamese with words of the other
//      language put in (LangContext), also with one word of lookahead
// Parameters for C to F are tuned on even lines (dev) and reported on odd lines (test).
// The trap set checks words that are real in both languages, such as "hats" and "hát": after
// English words the keys must stay, after Vietnamese words the Vietnamese word must stay.

using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;
using Vietype;

static class Eval
{
    const int EN = 0, VI = 1;
    static Dictionary<string, double> en, vi;
    static LangModel appModel;

    class Tok
    {
        public string Truth, Keys, Telex;
        public bool IsVi;          // the writer meant a Vietnamese word with marks
        public bool HasChoice;     // Keys and Telex differ, so a decision is needed
        public double EmitEn, EmitVi;
        public double ModelEn, ModelVi;  // the app's own scores, from LangModel
        public bool Trap;                // the word a trap line is about
    }

    class FParams
    {
        public double InsVi, InsEn, Decay, PriorVi, Cap;
        public override string ToString()
        {
            return string.Format(CultureInfo.InvariantCulture, "insertVi {0}, insertEn {1}, decay {2}, priorVi {3}, cap {4}", InsVi, InsEn, Decay, PriorVi, Cap);
        }
    }

    static List<Tok> MakeSentence(string s, List<string> roundTripFailures)
    {
        var toks = new List<Tok>();
        foreach (string w in s.Split(' '))
        {
            if (w.Length == 0) continue;
            var t = new Tok { Truth = w, IsVi = HasMarks(w) };
            t.Keys = t.IsVi ? ToTelex(w) : w;
            t.Telex = TypeTelex(t.Keys);
            if (t.IsVi && t.Telex != w && roundTripFailures != null) roundTripFailures.Add(w + " (keys " + t.Keys + " gave " + t.Telex + ")");
            t.HasChoice = t.Keys != t.Telex;
            toks.Add(t);
        }
        return toks;
    }

    static void ModelScores(List<List<Tok>> data, LangModel model)
    {
        foreach (var sent in data)
            foreach (Tok t in sent) { t.ModelEn = model.EmitEn(t.Keys); t.ModelVi = model.EmitVi(t.Telex); }
    }

    static bool[] DecideF(List<Tok> s, FParams p)
    {
        var ctx = new LangContext(p.InsVi, p.InsEn, p.Decay, p.PriorVi, p.Cap);
        var keep = new bool[s.Count];
        for (int i = 0; i < s.Count; i++)
        {
            bool? prev;
            double pair = i > 0 && appModel.IsPair(s[i - 1].Telex, s[i].Telex) ? LangModel.PairBonus : 0;
            keep[i] = ctx.Step(s[i].ModelEn, s[i].ModelVi, pair, out prev);
            if (prev.HasValue) keep[i - 1] = prev.Value;
        }
        return keep;
    }

    // Wrong decisions among the scored words. trapsOnly scores just the trap word of each line.
    static int Wrong(List<List<Tok>> data, Func<List<Tok>, bool[]> decide, bool trapsOnly, List<string> errors, out int decisions)
    {
        int wrong = 0; decisions = 0;
        foreach (var s in data)
        {
            bool[] keep = decide(s);
            for (int i = 0; i < s.Count; i++)
            {
                Tok t = s[i];
                if (!t.HasChoice || (trapsOnly && !t.Trap)) continue;
                decisions++;
                string output = keep[i] ? t.Telex : t.Keys;
                if (output == t.Truth) continue;
                wrong++;
                if (errors != null)
                    errors.Add(string.Format("  {0} -> {1}   in: {2}", t.Truth, output, string.Join(" ", s.Select(x => x.Truth).ToArray())));
            }
        }
        return wrong;
    }

    class TrapSet { public string Name; public List<List<Tok>> Dev = new List<List<Tok>>(), Test = new List<List<Tok>>(); }

    // One line per pair and lead-in. English side: lead + keys. Vietnamese side: lead + word.
    static List<TrapSet> BuildTraps()
    {
        var pairs = new List<KeyValuePair<string, string>>();
        foreach (var kv in vi.OrderBy(x => x.Key, StringComparer.Ordinal))
        {
            if (kv.Value < 3.5 || !Engine.IsValidVietnamese(kv.Key)) continue;
            string keys = ToTelex(kv.Key);
            double z;
            if (keys == kv.Key || keys.Length < 3 || !en.TryGetValue(keys, out z) || z < 3.5) continue;
            if (TypeTelex(keys) != kv.Key) continue;
            pairs.Add(new KeyValuePair<string, string>(keys, kv.Key));
        }
        string[][] enLeads = {
            new[] { "the", "my" }, new[] { "I like", "we have" },
            new[] { "I like the", "we have two", "look at my" } };
        string[][] viLeads = {
            new[] { "em", "cái" }, new[] { "em thích", "anh có" },
            new[] { "em thích cái", "hôm nay anh", "mình không có" } };
        var sets = new List<TrapSet>();
        for (int side = 0; side < 2; side++)
            for (int len = 0; len <= 3; len++)
            {
                var set = new TrapSet { Name = (side == 0 ? "English line, " : "Vietnamese line, ") + (len < 3 ? (len + 1) + " word(s) before" : "3 words before, 1 after") };
                string[] leads = (side == 0 ? enLeads : viLeads)[Math.Min(len, 2)];
                string tail = len < 3 ? "" : side == 0 ? " today" : " lắm";
                for (int i = 0; i < pairs.Count; i++)
                    foreach (string lead in leads)
                    {
                        string word = side == 0 ? pairs[i].Key : pairs[i].Value;
                        List<Tok> s = MakeSentence(lead + " " + word + tail, null);
                        s[lead.Split(' ').Length].Trap = true;
                        (i % 2 == 0 ? set.Dev : set.Test).Add(s);
                    }
                sets.Add(set);
            }
        Console.WriteLine("Trap set: {0} pairs where the keys are an English word and the result a Vietnamese word (both Zipf 3.5 or more)", pairs.Count);
        return sets;
    }

    static Dictionary<string, double> Load(string path)
    {
        var d = new Dictionary<string, double>();
        foreach (string line in File.ReadAllLines(path, Encoding.UTF8))
        {
            int t = line.IndexOf('\t');
            if (t > 0) d[line.Substring(0, t)] = double.Parse(line.Substring(t + 1), CultureInfo.InvariantCulture);
        }
        return d;
    }

    // Telex keys for a word: modifier keys right after each letter, tone key at the end.
    static string ToTelex(string word)
    {
        string[] rowKeys = { "a", "aw", "aa", "e", "ee", "i", "o", "oo", "ow", "u", "uw", "y" };
        string toneKeys = " sfrxj";
        var sb = new StringBuilder();
        int tone = 0;
        foreach (char c in word)
        {
            int i = Engine.Lower.IndexOf(c);
            bool up = false;
            if (i < 0) { i = Engine.Upper.IndexOf(c); up = i >= 0; }
            if (i >= 0)
            {
                string k = rowKeys[i / 6];
                sb.Append(up ? char.ToUpperInvariant(k[0]) + k.Substring(1) : k);
                if (i % 6 != 0) tone = i % 6;
            }
            else if (c == 'đ') sb.Append("dd");
            else if (c == 'Đ') sb.Append("Dd");
            else sb.Append(c);
        }
        if (tone != 0) sb.Append(toneKeys[tone]);
        return sb.ToString();
    }

    // Other key orders for the same word: the tone key right after its vowel, and every
    // mark key after the plain letters ("nguoiwf").
    static IEnumerable<string> KeyOrders(string word)
    {
        string[] rowKeys = { "a", "aw", "aa", "e", "ee", "i", "o", "oo", "ow", "u", "uw", "y" };
        string toneKeys = " sfrxj";
        var early = new StringBuilder(); var plain = new StringBuilder(); var marks = new StringBuilder();
        char tone = '\0';
        foreach (char c in word)
        {
            int i = Engine.Lower.IndexOf(c);
            if (i >= 0)
            {
                string k = rowKeys[i / 6];
                early.Append(k); plain.Append(k[0]);
                if (k.Length > 1) marks.Append(k[1]);
                if (i % 6 != 0) { early.Append(toneKeys[i % 6]); tone = toneKeys[i % 6]; }
            }
            else if (c == 'đ') { early.Append("dd"); plain.Append('d'); marks.Append('d'); }
            else { early.Append(c); plain.Append(c); }
        }
        yield return ToTelex(word);
        yield return early.ToString();
        yield return plain.ToString() + marks + (tone == '\0' ? "" : tone.ToString());
    }

    static bool HasMarks(string w)
    {
        foreach (char c in w) if (c > 127) return true;
        return false;
    }

    static string TypeTelex(string keys)
    {
        string w = "";
        foreach (char k in keys) w = Engine.Process(w, k, InputMethod.Telex, false);
        return w;
    }

    static double Zipf(Dictionary<string, double> d, string w, double floor)
    {
        double z;
        return d.TryGetValue(w.ToLowerInvariant(), out z) ? z : floor;
    }

    static List<List<Tok>> LoadSentences(string path, List<string> roundTripFailures)
    {
        var result = new List<List<Tok>>();
        foreach (string line in File.ReadAllLines(path, Encoding.UTF8))
        {
            string s = line.Trim();
            if (s.Length == 0 || s[0] == '#') continue;
            result.Add(MakeSentence(s, roundTripFailures));
        }
        return result;
    }

    class Params { public double Bias, Switch, EnFloor = 1.0, ViFloor = 1.5; }

    static void Emissions(List<List<Tok>> data, Params p)
    {
        foreach (var sent in data)
            foreach (Tok t in sent)
            {
                t.EmitEn = Zipf(en, t.Keys, p.EnFloor) + p.Bias;
                t.EmitVi = Engine.IsValidVietnamese(t.Telex) ? Zipf(vi, t.Telex, p.ViFloor) : -20;
            }
    }

    static double LogAdd(double a, double b)
    {
        double m = Math.Max(a, b);
        return m + Math.Log10(Math.Pow(10, a - m) + Math.Pow(10, b - m));
    }

    // Returns, for each token, true when the method keeps the Telex (Vietnamese) form.
    static bool[] Decide(char method, List<Tok> s, Params p)
    {
        var keepTelex = new bool[s.Count];
        if (method == 'A') { for (int i = 0; i < s.Count; i++) keepTelex[i] = true; return keepTelex; }
        if (method == 'B')
        {
            for (int i = 0; i < s.Count; i++) keepTelex[i] = Engine.IsValidVietnamese(s[i].Telex);
            return keepTelex;
        }
        if (method == 'C')
        {
            for (int i = 0; i < s.Count; i++) keepTelex[i] = s[i].EmitVi >= s[i].EmitEn;
            return keepTelex;
        }
        double stay = Math.Log10(1 - p.Switch), sw = Math.Log10(p.Switch);
        var alpha = new double[s.Count, 2];
        for (int i = 0; i < s.Count; i++)
        {
            for (int L = 0; L < 2; L++)
            {
                double emit = L == EN ? s[i].EmitEn : s[i].EmitVi;
                double prior = i == 0 ? Math.Log10(0.5)
                    : LogAdd(alpha[i - 1, L] + stay, alpha[i - 1, 1 - L] + sw);
                alpha[i, L] = prior + emit;
            }
            keepTelex[i] = alpha[i, VI] >= alpha[i, EN];
            if (method == 'E' && i > 0)
            {
                // Re-decide the previous word with the current word as evidence.
                double viPrev = alpha[i - 1, VI] + LogAdd(stay + s[i].EmitVi, sw + s[i].EmitEn);
                double enPrev = alpha[i - 1, EN] + LogAdd(stay + s[i].EmitEn, sw + s[i].EmitVi);
                keepTelex[i - 1] = viPrev >= enPrev;
            }
        }
        return keepTelex;
    }

    class Score { public int Decisions, ViBroken, EnBroken; public int Errors { get { return ViBroken + EnBroken; } } }

    static Score Run(char method, List<List<Tok>> data, Params p, List<string> errors)
    {
        Emissions(data, p);
        var sc = new Score();
        foreach (var s in data)
        {
            bool[] keep = Decide(method, s, p);
            for (int i = 0; i < s.Count; i++)
            {
                Tok t = s[i];
                if (!t.HasChoice) continue;
                sc.Decisions++;
                string output = keep[i] ? t.Telex : t.Keys;
                if (output == t.Truth) continue;
                if (t.IsVi) sc.ViBroken++; else sc.EnBroken++;
                if (errors != null)
                    errors.Add(string.Format("  {0} -> {1}   in: {2}", t.Truth, output,
                        string.Join(" ", s.Select(x => x.Truth).ToArray())));
            }
        }
        return sc;
    }

    static int Main(string[] args)
    {
        Console.OutputEncoding = Encoding.UTF8;
        string root = args.Length > 0 ? args[0] : ".";
        en = Load(Path.Combine(root, "data", "en-freq.tsv"));
        vi = Load(Path.Combine(root, "data", "vi-freq.tsv"));
        var rt = new List<string>();
        var all = LoadSentences(Path.Combine(root, "eval", "sentences.txt"), rt);
        var dev = all.Where((s, i) => i % 2 == 0).ToList();
        var test = all.Where((s, i) => i % 2 == 1).ToList();
        int words = all.Sum(s => s.Count), choices = all.Sum(s => s.Count(t => t.HasChoice));
        Console.WriteLine("{0} sentences, {1} words, {2} words where Telex changes the keys", all.Count, words, choices);
        if (rt.Count > 0)
        {
            Console.WriteLine("Engine round-trip failures (Telex keys did not give the word back):");
            foreach (string r in rt) Console.WriteLine("  " + r);
        }

        var best = new Dictionary<char, Params>();
        foreach (char m in "CDE")
        {
            Params bp = null; int bestErr = int.MaxValue;
            double[] switches = m == 'C' ? new[] { 0.1 } : new[] { 0.01, 0.02, 0.05, 0.1, 0.2, 0.3 };
            foreach (double s in switches)
                for (double b = -2; b <= 2.001; b += 0.25)
                {
                    var p = new Params { Bias = b, Switch = s };
                    int e = Run(m, dev, p, null).Errors;
                    if (e < bestErr) { bestErr = e; bp = p; }
                }
            best[m] = bp;
        }
        best['A'] = new Params(); best['B'] = new Params();

        Console.WriteLine();
        Console.WriteLine("method  test errors / decisions   all errors / decisions   Vietnamese broken  English broken   parameters");
        foreach (char m in "ABCDE")
        {
            Params p = best[m];
            Score t = Run(m, test, p, null), a = Run(m, all, p, null);
            Console.WriteLine("  {0}     {1,4} / {2,-4} ({3,5:0.0}%)      {4,4} / {5,-4} ({6,5:0.0}%)     {7,6}           {8,6}        {9}",
                m, t.Errors, t.Decisions, 100.0 * (t.Decisions - t.Errors) / t.Decisions,
                a.Errors, a.Decisions, 100.0 * (a.Decisions - a.Errors) / a.Decisions, a.ViBroken, a.EnBroken,
                m == 'A' || m == 'B' ? "" : string.Format(CultureInfo.InvariantCulture, "bias {0:0.00}, switch {1}", p.Bias, p.Switch));
        }
        // F: tuned on the dev lines and the dev half of the trap set together.
        var pairSet = new HashSet<string>();
        foreach (string line in File.ReadAllLines(Path.Combine(root, "data", "vi-pairs.tsv"), Encoding.UTF8))
            if (line.Length > 0) pairSet.Add(line.Replace('\t', ' '));
        var model = new LangModel(
            en.ToDictionary(kv => kv.Key, kv => (float)kv.Value),
            vi.ToDictionary(kv => kv.Key, kv => (float)kv.Value), pairSet);
        appModel = model;
        Console.WriteLine();
        List<TrapSet> traps = BuildTraps();
        ModelScores(all, model);
        foreach (TrapSet ts in traps) { ModelScores(ts.Dev, model); ModelScores(ts.Test, model); Emissions(ts.Dev, best['E']); Emissions(ts.Test, best['E']); }
        var trapDevEn = traps.Where(x => x.Name.StartsWith("English")).SelectMany(x => x.Dev).ToList();
        var trapDevVi = traps.Where(x => x.Name.StartsWith("Vietnamese")).SelectMany(x => x.Dev).ToList();
        FParams bestF = null; double bestScore = double.MaxValue; int n;
        var grid = new List<KeyValuePair<double, string>>();
        foreach (double insVi in new[] { 0.005, 0.01, 0.02, 0.05 })
            foreach (double insEn in new[] { 0.1, 0.15, 0.2, 0.25, 0.3, 0.4 })
                foreach (double decay in new[] { 0.8, 0.9, 1.0 })
                    foreach (double capV in new[] { 4.5, 5.0, 5.5, 6.0, 99 })
                    {
                        double priorVi = 0.5;
                        var fp = new FParams { InsVi = insVi, InsEn = insEn, Decay = decay, PriorVi = priorVi, Cap = capV };
                        Func<List<Tok>, bool[]> d = s => DecideF(s, fp);
                        int nS, nE, nV;
                        int wS = Wrong(dev, d, false, null, out nS), wE = Wrong(trapDevEn, d, true, null, out nE), wV = Wrong(trapDevVi, d, true, null, out nV);
                        // The sentences count double: they are real mixed lines, the traps are templates.
                        double score = 2.0 * wS / nS + (double)wE / nE + (double)wV / nV;
                        grid.Add(new KeyValuePair<double, string>(score, string.Format("  {0,-60} sentences {1,2}/{2}  English traps {3,3}/{4}  Vietnamese traps {5,3}/{6}", fp, wS, nS, wE, nE, wV, nV)));
                        if (score < bestScore) { bestScore = score; bestF = fp; }
                    }
        Console.WriteLine("Best 12 settings on the dev halves:");
        foreach (var g in grid.OrderBy(x => x.Key).Take(12)) Console.WriteLine(g.Value);

        // The search runs to the edge of the grid, because the trap lines reward trusting the
        // context without limit. This table shows the trade on all lines, from mild to extreme.
        var trapAllEn = traps.Where(x => x.Name.StartsWith("English")).SelectMany(x => x.Dev.Concat(x.Test)).ToList();
        var trapAllVi = traps.Where(x => x.Name.StartsWith("Vietnamese")).SelectMany(x => x.Dev.Concat(x.Test)).ToList();
        Console.WriteLine();
        Console.WriteLine("Range of settings on all lines:");
        double[][] cands = {
            new[] { 0.02, 0.25, 0.8, 99 }, new[] { 0.02, 0.25, 0.8, 6.0 }, new[] { 0.02, 0.25, 0.8, 5.5 }, new[] { 0.02, 0.25, 0.8, 5.0 }, new[] { 0.02, 0.25, 0.8, 4.5 },
            new[] { 0.02, 0.3, 0.8, 5.0 }, new[] { 0.02, 0.2, 0.8, 5.0 }, new[] { 0.02, 0.25, 0.9, 5.0 }, new[] { 0.02, 0.25, 1.0, 5.0 },
            new[] { 0.01, 0.25, 0.8, 5.0 }, new[] { 0.01, 0.25, 0.9, 5.0 }, new[] { 0.01, 0.3, 0.9, 5.0 }, new[] { 0.05, 0.25, 0.8, 5.0 },
            new[] { 0.01, 0.25, 0.9, 5.5 }, new[] { 0.01, 0.3, 0.9, 5.5 }, new[] { 0.02, 0.3, 0.9, 5.5 }, new[] { 0.005, 0.25, 0.9, 5.0 } };
        foreach (double[] c in cands)
        {
            var fp = new FParams { InsVi = c[0], InsEn = c[1], Decay = c[2], PriorVi = 0.5, Cap = c[3] };
            Func<List<Tok>, bool[]> d = s => DecideF(s, fp);
            int nS, nE, nV;
            int wS = Wrong(all, d, false, null, out nS), wE = Wrong(trapAllEn, d, true, null, out nE), wV = Wrong(trapAllVi, d, true, null, out nV);
            Console.WriteLine("  {0,-60} sentences {1,2}/{2}  English traps {3,3}/{4} ({5:0.0}%)  Vietnamese traps {6,3}/{7} ({8:0.0}%)", fp, wS, nS, wE, nE, 100.0 * wE / nE, wV, nV, 100.0 * wV / nV);
        }
        Func<List<Tok>, bool[]> eAll = s => Decide('E', s, best['E']);
        foreach (TrapSet ts in traps) { Emissions(ts.Dev, best['E']); Emissions(ts.Test, best['E']); }
        Emissions(all, best['E']);
        int oS, oE, oV;
        int owS = Wrong(all, eAll, false, null, out oS), owE = Wrong(trapAllEn, eAll, true, null, out oE), owV = Wrong(trapAllVi, eAll, true, null, out oV);
        Console.WriteLine("  {0,-60} sentences {1,2}/{2}  English traps {3,3}/{4} ({5:0.0}%)  Vietnamese traps {6,3}/{7} ({8:0.0}%)", "E, v0.3.3", owS, oS, owE, oE, 100.0 * owE / oE, owV, oV, 100.0 * owV / oV);
        var appF = new FParams { InsVi = LangContext.DefaultInsertVi, InsEn = LangContext.DefaultInsertEn, Decay = LangContext.DefaultDecay, PriorVi = LangContext.DefaultPriorVi, Cap = LangContext.DefaultCap };
        Console.WriteLine("F tuned: {0}", bestF);
        Console.WriteLine("F in the app: {0}", appF);
        Emissions(all, best['E']);
        Func<List<Tok>, bool[]> oldE = s => Decide('E', s, best['E']);
        Func<List<Tok>, bool[]> tunedF = s => DecideF(s, bestF);
        Func<List<Tok>, bool[]> shippedF = s => DecideF(s, appF);
        Console.WriteLine();
        Console.WriteLine("{0,-44} {1,14} {2,14} {3,14}", "wrong / decisions (test half)", "E, v0.3.3", "F tuned", "F in the app");
        var rowsOut = new List<KeyValuePair<string, List<List<Tok>>>>();
        rowsOut.Add(new KeyValuePair<string, List<List<Tok>>>("157 sentences, odd lines", test));
        rowsOut.Add(new KeyValuePair<string, List<List<Tok>>>("157 sentences, all lines", all));
        foreach (TrapSet ts in traps) rowsOut.Add(new KeyValuePair<string, List<List<Tok>>>("trap: " + ts.Name, ts.Test));
        foreach (var row in rowsOut)
        {
            bool trapRow = row.Key.StartsWith("trap");
            int a1 = Wrong(row.Value, oldE, trapRow, null, out n);
            int a2 = Wrong(row.Value, tunedF, trapRow, null, out n);
            int a3 = Wrong(row.Value, shippedF, trapRow, null, out n);
            Console.WriteLine("{0,-44} {1,7} / {2,-4} {3,7} / {2,-4} {4,7} / {2,-4}", row.Key, a1, n, a2, a3);
        }
        var fErrs = new List<string>();
        Wrong(all, shippedF, false, fErrs, out n);
        Console.WriteLine();
        Console.WriteLine("Errors left by F in the app on the 157 sentences ({0}):", fErrs.Count);
        foreach (string e in fErrs) Console.WriteLine(e);

        // P: the app's own code path (Composer with LangModel), typing each line key by key.
        var pErrors = new List<string>();
        foreach (var s in all)
        {
            var c = new Composer { Model = model };
            var text = new StringBuilder();
            for (int i = 0; i < s.Count; i++)
            {
                foreach (char k in s[i].Keys)
                {
                    Edit e = c.Letter(k);
                    if (e == null) text.Append(k);
                    else { text.Length -= e.Backspaces; text.Append(e.Text); }
                }
                char sep = i == s.Count - 1 ? '\n' : ' ';
                Edit end = c.WordEnd(sep);
                if (end != null) { text.Length -= end.Backspaces; text.Append(end.Text); }
                text.Append(sep);
            }
            string[] got = text.ToString().TrimEnd('\n').Split(' ');
            for (int i = 0; i < s.Count; i++)
                if (i >= got.Length || got[i] != s[i].Truth)
                    pErrors.Add(string.Format("  {0} -> {1}   in: {2}", s[i].Truth, i < got.Length ? got[i] : "(missing)",
                        string.Join(" ", s.Select(x => x.Truth).ToArray())));
        }
        Console.WriteLine();
        Console.WriteLine("P, the app's Composer: {0} wrong of {1} decisions ({2:0.0}%)",
            pErrors.Count, choices, 100.0 * (choices - pErrors.Count) / choices);

        // V: the app must never turn a Vietnamese syllable back into keys while it is typed.
        // Every Vietnamese token in the table, in three key orders, goes through the Composer
        // letter by letter; the screen must match the plain engine.
        int vChecked = 0; var vErrors = new List<string>();
        foreach (string token in vi.Keys)
            foreach (string keys in KeyOrders(token).Distinct())
            {
                string want = TypeTelex(keys);
                if (!Engine.IsValidVietnamese(want)) continue;
                vChecked++;
                var c = new Composer { Model = model };
                var text = new StringBuilder();
                foreach (char k in keys)
                {
                    Edit e = c.Letter(k);
                    if (e == null) text.Append(k);
                    else { text.Length -= e.Backspaces; text.Append(e.Text); }
                }
                if (text.ToString() != want && vErrors.Count < 40)
                    vErrors.Add(string.Format("  keys {0}: screen {1}, engine {2}", keys, text, want));
                else if (text.ToString() != want) vErrors.Add("");
            }
        Console.WriteLine();
        Console.WriteLine("V, Vietnamese syllables typed in 3 key orders: {0} wrong of {1}", vErrors.Count, vChecked);
        foreach (string e in vErrors.Take(40)) Console.WriteLine(e);

        foreach (char m in "BE")
        {
            var errs = new List<string>();
            Run(m, all, best[m], errs);
            Console.WriteLine();
            Console.WriteLine("Errors left by method {0} ({1}):", m, errs.Count);
            foreach (string e in errs) Console.WriteLine(e);
        }
        return 0;
    }
}
