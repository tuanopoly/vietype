// Tests for Usage and the Composer counters (roadmap M3, decision D16).

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Text.RegularExpressions;
using Microsoft.Win32;
using Vietype;

static class UsageTests
{
    static int passed, failed;

    static void Assert(bool cond, string label)
    {
        if (cond) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL usage: {0}", label);
    }

    static void Eq(int got, int expected, string label)
    {
        if (got == expected) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL usage: {0}: got {1}, expected {2}", label, got, expected);
    }

    static void Eq(string got, string expected, string label)
    {
        if (got == expected) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL usage: {0}: got \"{1}\", expected \"{2}\"", label, got, expected);
    }

    static readonly Regex[] SummaryForms =
    {
        new Regex(@"^vietype \d{1,3}\.\d{1,3}\.\d{1,3}, số liệu sử dụng$"),
        new Regex(@"^Chỉ là số đếm: không có phím, không có chữ, không có tên chương trình\.$"),
        new Regex(@"^Chưa có số liệu\.$"),
        new Regex(@"^ngày, bản, số chữ, Shift hai lần, Ctrl\+Shift, tự trả phím$"),
        new Regex(@"^\d{4}-\d{2}-\d{2}, \d{1,3}\.\d{1,3}\.\d{1,3}, \d{1,8}, \d{1,8}, \d{1,8}, \d{1,8}$"),
        new Regex(@"^Tổng \d{1,2} ngày: \d+ chữ, \d+ lần Shift hai lần, \d+ lần Ctrl\+Shift, \d+ lần tự trả phím\.$"),
        new Regex(@"^Shift hai lần trên 100 chữ: \d+\.\d{2}$")
    };

    static bool AllLinesMatchForms(string summary)
    {
        if (!summary.EndsWith("\r\n")) return false;
        string[] lines = summary.Split(new[] { "\r\n" }, StringSplitOptions.None);
        for (int i = 0; i < lines.Length - 1; i++)
        {
            bool ok = false;
            foreach (Regex r in SummaryForms) if (r.IsMatch(lines[i])) { ok = true; break; }
            if (!ok) return false;
        }
        return lines[lines.Length - 1].Length == 0;
    }

    static void UsageClass()
    {
        var d1 = new DateTime(2026, 12, 1);
        Eq(Usage.Name(d1), "2026-12-01", "Name(d1)");

        var empty = new Usage();
        Eq(empty.Summary("0.6.0"),
            "vietype 0.6.0, số liệu sử dụng\r\n" +
            "Chỉ là số đếm: không có phím, không có chữ, không có tên chương trình.\r\n" +
            "Chưa có số liệu.\r\n",
            "empty Summary");

        var u = new Usage();
        u.Add(d1, "0.6.0", 1532, 12, 3, 87);
        u.Add(d1.AddDays(1), "0.6.0", 980, 4, 0, 51);
        Eq(u.Row(d1), "0.6.0 1532 12 3 87", "Row(d1)");

        string expectedSummary =
            "vietype 0.6.0, số liệu sử dụng\r\n" +
            "Chỉ là số đếm: không có phím, không có chữ, không có tên chương trình.\r\n" +
            "ngày, bản, số chữ, Shift hai lần, Ctrl+Shift, tự trả phím\r\n" +
            "2026-12-01, 0.6.0, 1532, 12, 3, 87\r\n" +
            "2026-12-02, 0.6.0, 980, 4, 0, 51\r\n" +
            "Tổng 2 ngày: 2512 chữ, 16 lần Shift hai lần, 3 lần Ctrl+Shift, 138 lần tự trả phím.\r\n" +
            "Shift hai lần trên 100 chữ: 0.63\r\n";
        string gotSummary = u.Summary("0.6.0");
        Eq(gotSummary, expectedSummary, "two-day Summary");
        Eq(gotSummary.Length, 352, "two-day Summary length");

        u.Add(d1.AddDays(1), "0.6.1", 20, 1, 1, 1);
        Eq(u.Row(d1.AddDays(1)), "0.6.1 1000 5 1 52", "Add updates version and sums");

        u.Add(d1, "0.6.0", int.MaxValue, -5, 0, 0);
        Eq(u.Row(d1), "0.6.0 99999999 12 3 87", "Add caps at 99999999 and ignores negative");

        u.Add(d1, "evil text", 1, 1, 1, 1);
        Eq(u.Row(d1), "0.6.0 99999999 12 3 87", "Add rejects bad version");

        // Roll-over: 40 days
        var roll = new Usage();
        for (int i = 0; i < 40; i++)
            roll.Add(d1.AddDays(i), "0.6.0", i + 1, 0, 0, 0);
        Eq(roll.Days, 40, "roll-over before Expire");
        List<string> gone = roll.Expire(d1.AddDays(39));
        Eq(gone.Count, 10, "roll-over Expire count");
        Eq(roll.Days, 30, "roll-over Days left");
        Assert(gone.Contains("2026-12-10"), "2026-12-10 is among the expired names");
        Assert(!gone.Contains("2026-12-11"), "2026-12-11 is not among the expired names");
        Eq(roll.Row(d1.AddDays(10)), "0.6.0 11 0 0 0", "Row(d1 + 10)");

        // Future dates
        var fut = new Usage();
        fut.Add(d1.AddDays(1), "0.6.0", 1, 0, 0, 0);
        fut.Add(d1.AddDays(2), "0.6.0", 2, 0, 0, 0);
        List<string> futGone = fut.Expire(d1);
        Eq(futGone.Count, 1, "future Expire returns one name");
        Assert(futGone.Contains("2026-12-03"), "future Expire drops d1 + 2");
        Eq(fut.Days, 1, "future Expire keeps tomorrow");

        // 30-day summary lengths
        var max30 = new Usage();
        for (int i = 0; i < 30; i++)
            max30.Add(d1.AddDays(i), "255.255.255", Usage.MaxCount, Usage.MaxCount, Usage.MaxCount, Usage.MaxCount);
        Eq(max30.Summary("255.255.255").Length, 2271, "30 days at limit summary length");

        var norm30 = new Usage();
        for (int i = 0; i < 30; i++)
            norm30.Add(d1.AddDays(i), "0.6.0", 2500, 12, 3, 140);
        Eq(norm30.Summary("0.6.0").Length, 1397, "30 days normal summary length");

        // Load
        var loaded = new Usage();
        Assert(loaded.Load("2026-12-05", "0.6.0 1 2 3 4"), "Load valid 1");
        Assert(loaded.Load("2026-12-06", "0.6.0 99999999 0 0 0"), "Load valid 2");
        Assert(loaded.Load("2026-12-07", "1.22.333 0 0 0 0"), "Load valid 3");
        Assert(!loaded.Load("2026-12-05", "0.6.0 1 2 3 4"), "Load duplicate date rejected");

        string[] badNames = { "2026-13-05", "2026-02-30", "2026-12-5", "1999-12-05", "2026-12-06 ", null, "" };
        foreach (string name in badNames)
            Assert(!loaded.Load(name, "0.6.0 1 2 3 4"), "Load rejects bad name \"" + (name ?? "<null>") + "\"");

        string[] badData = {
            "0.6.0 1 2 3",
            "0.6.0 1 2 3 4 5",
            "0.6.0  1 2 3 4",
            "0.6.0 1 2 3 -4",
            "0.6.0 1 2 3 123456789",
            "hello 1 2 3 4",
            "0.6 1 2 3 4",
            "0.6.0 1 2 3 4\r\nmật khẩu",
            null,
            "0.6.0 \u0661 2 3 4",
            "0.6.0 1 2 3 4 "
        };
        foreach (string data in badData)
            Assert(!loaded.Load("2026-12-08", data), "Load rejects bad data \"" + (data ?? "<null>") + "\"");

        Assert(AllLinesMatchForms(loaded.Summary("0.6.0")), "every line of Summary matches one of the seven forms");

        LoadUsageExpandStringAudit();
    }

    // Audit area 4: a REG_EXPAND_SZ value containing a numeric environment variable (such as
    // %NUMBER_OF_PROCESSORS%) expands under default RegistryKey.GetValue(name) into digits
    // that Usage.Load accepts, leaking environment values into the copied summary.
    static void LoadUsageExpandStringAudit()
    {
        string tempKey = @"Software\vietype-usage-test-" + Process.GetCurrentProcess().Id;
        try
        {
            using (RegistryKey k = Registry.CurrentUser.CreateSubKey(tempKey))
            {
                k.SetValue("2026-12-05", "0.6.0 %NUMBER_OF_PROCESSORS% 0 0 0", RegistryValueKind.ExpandString);
                string expanded = k.GetValue("2026-12-05") as string;
                string raw = k.GetValue("2026-12-05", null, RegistryValueOptions.DoNotExpandEnvironmentNames) as string;
                var uExpanded = new Usage();
                var uRaw = new Usage();
                Assert(uExpanded.Load("2026-12-05", expanded), "REG_EXPAND_SZ expands %NUMBER_OF_PROCESSORS% into a loadable row with default GetValue");
                Assert(!uRaw.Load("2026-12-05", raw), "REG_EXPAND_SZ with DoNotExpandEnvironmentNames is rejected by Usage.Load");
                Assert(k.GetValueKind("2026-12-05") == RegistryValueKind.ExpandString, "REG_EXPAND_SZ has ExpandString kind");
            }
        }
        finally
        {
            try { Registry.CurrentUser.DeleteSubKeyTree(tempKey, false); }
            catch (Exception) { }
        }

        string trayPath = @"src\TrayApp.cs";
        if (File.Exists(trayPath))
        {
            string src = File.ReadAllText(trayPath);
            int idx = src.IndexOf("void LoadUsage()", StringComparison.Ordinal);
            int end = idx >= 0 ? src.IndexOf("void FlushUsage(", idx, StringComparison.Ordinal) : -1;
            string body = idx >= 0 && end > idx ? src.Substring(idx, end - idx) : "";
            Assert(body.Contains("RegistryValueKind.String") && body.Contains("DoNotExpandEnvironmentNames"),
                "LoadUsage rejects REG_EXPAND_SZ and does not expand environment variables");
        }
    }

    static void Feed(Composer c, string keys)
    {
        foreach (char k in keys)
        {
            if (k == ' ' || k == '\n' || k == '\t' || k == '.') c.WordEnd(k);
            else if (k == '<') c.Backspace();
            else if (k == '^') c.Flip();
            else c.Letter(k);
        }
    }

    static void CheckComposer(LangModel model, string keys, int words, int flips, int restores)
    {
        var c = new Composer { Shortcuts = Features.DefaultShortcuts(), Model = model };
        Feed(c, keys);
        string label = "composer \"" + keys.Replace("\n", "\\n").Replace("\t", "\\t") + "\"";
        bool ok = c.WordsEnded == words && c.Flips == flips && c.Restores == restores;
        if (ok) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL usage: {0}: got ({1}, {2}, {3}), expected ({4}, {5}, {6})",
            label, c.WordsEnded, c.Flips, c.Restores, words, flips, restores);
    }

    static void ComposerCounters()
    {
        LangModel model = LangModel.FromResource();
        CheckComposer(model, "tool ", 1, 0, 1);
        CheckComposer(model, "tieengs vieetj ", 2, 0, 0);
        CheckComposer(model, "hair^ ", 1, 1, 0);
        CheckComposer(model, "hair ^", 1, 1, 0);
        CheckComposer(model, "class ", 1, 0, 0);
        CheckComposer(model, "toool ", 1, 0, 0);
        CheckComposer(model, "anh test thwr ", 3, 0, 1);
        CheckComposer(model, "I like hats ", 3, 0, 1);
        CheckComposer(model, "em ddi hats ", 3, 0, 0);
        CheckComposer(model, "the list ", 2, 0, 1);
        CheckComposer(model, "hasn't ", 1, 0, 1);
        CheckComposer(model, "ko ", 1, 0, 0);
        CheckComposer(model, "tooi\n", 1, 0, 0);
        CheckComposer(model, "tieengs", 0, 0, 0);
        CheckComposer(model, "a b c d e f ", 6, 0, 0);
        CheckComposer(model, "dc. ", 1, 0, 0);
        CheckComposer(model, "tool< ", 1, 0, 2);
        CheckComposer(model, "tool<i ", 1, 0, 1);

        var r = new Composer { Shortcuts = Features.DefaultShortcuts(), Model = model };
        Feed(r, "tool tieengs ");
        r.Reset();
        Feed(r, "hair^ ");
        Assert(r.WordsEnded == 3 && r.Flips == 1 && r.Restores == 1,
            "Reset keeps counters: got (" + r.WordsEnded + ", " + r.Flips + ", " + r.Restores + "), expected (3, 1, 1)");
    }

    public static void Run(ref int p, ref int f)
    {
        passed = 0;
        failed = 0;
        UsageClass();
        ComposerCounters();
        Console.WriteLine("usage: {0} checks", passed + failed);
        p += passed;
        f += failed;
    }
}
