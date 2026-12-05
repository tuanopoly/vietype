// Tests for UpdateCheck (roadmap U1). None of these touches the network.

using System;
using System.Text;
using Vietype;

static class UpdateCheckTests
{
    static int passed, failed;

    static void Assert(bool cond, string label)
    {
        if (cond) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL update check: {0}", label);
    }

    static void Eq(int got, int expected, string label)
    {
        if (got == expected) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL update check: {0}: got 0x{1:X8}, expected 0x{2:X8}", label, got, expected);
    }

    static void Eq(string got, string expected, string label)
    {
        if (got == expected) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL update check: {0}: got \"{1}\", expected \"{2}\"", label, got, expected);
    }

    static byte[] Utf8(string s) { return Encoding.UTF8.GetBytes(s); }

    static int ParseStr(string s)
    {
        byte[] b = Utf8(s);
        return UpdateCheck.ParseTag(b, b.Length);
    }

    static void Schedule()
    {
        long t0 = new DateTime(2026, 12, 5, 10, 0, 0, DateTimeKind.Utc).Ticks;
        long day = UpdateCheck.DayTicks, hour = UpdateCheck.HourTicks;

        Assert(UpdateCheck.Due(t0, 0), "last 0: due");
        Assert(UpdateCheck.Due(t0, -5), "last -5: due");
        Assert(!UpdateCheck.Due(t0, t0), "same time: not due");
        Assert(!UpdateCheck.Due(t0 + day - 1, t0), "24 h - 1 tick: not due");
        Assert(UpdateCheck.Due(t0 + day, t0), "24 h: due");
        Assert(!UpdateCheck.Due(t0, t0 + hour), "t0 + 1 h: not due");
        Assert(UpdateCheck.Due(t0, t0 + hour + 1), "t0 + 1 h + 1 tick: due");
        Assert(UpdateCheck.Due(t0, long.MaxValue), "long.MaxValue: due");

        Eq(UpdateCheck.Next(true, true, false, 120, t0 + day, t0), UpdateCheck.Ask, "Next: Ask");
        Eq(UpdateCheck.Next(true, false, false, 120, t0 + day, t0), UpdateCheck.Notice, "Next: Notice");
        Eq(UpdateCheck.Next(false, true, false, 120, t0 + day, t0), UpdateCheck.Wait, "Next: off, notice shown");
        Eq(UpdateCheck.Next(false, false, false, 120, t0 + day, 0), UpdateCheck.Wait, "Next: off, first time");
        Eq(UpdateCheck.Next(true, true, true, 120, t0 + day, t0), UpdateCheck.Wait, "Next: busy");
        Eq(UpdateCheck.Next(true, true, false, 119, t0 + day, t0), UpdateCheck.Wait, "Next: settled 119");
        Eq(UpdateCheck.Next(true, true, false, 120, t0 + day - 1, t0), UpdateCheck.Wait, "Next: 24 h - 1 tick");

        // Audit area 5: a clock step backward by > 1 h after a notice or request (e.g. NTP
        // syncing a fast BIOS clock) or a corrupt future UpdateLast must not send Ask immediately.
        Assert(UpdateCheck.Next(true, true, false, 120, t0 - 2 * hour, t0) != UpdateCheck.Ask,
            "Next: backward clock step > 1 h after notice or check does not Ask");
        Assert(UpdateCheck.Next(true, true, false, 120, t0, long.MaxValue) != UpdateCheck.Ask,
            "Next: corrupt future UpdateLast does not Ask immediately");
        Eq(UpdateCheck.Next(true, false, false, 120, t0 - 2 * hour, t0), UpdateCheck.Notice,
            "Next: backward clock step > 1 h before notice still shows Notice");
    }

    static void Versions()
    {
        int v059 = UpdateCheck.Encode(0, 5, 9);
        int v060 = UpdateCheck.Encode(0, 6, 0);
        int v061 = UpdateCheck.Encode(0, 6, 1);
        int v062 = UpdateCheck.Encode(0, 6, 2);

        Eq(v060, 0x56000600, "Encode(0, 6, 0)");
        Eq(UpdateCheck.Encode(256, 0, 0), 0, "Encode(256, 0, 0)");
        Eq(UpdateCheck.Encode(-1, 0, 0), 0, "Encode(-1, 0, 0)");
        Eq(UpdateCheck.Text(0x56000600), "0.6.0", "Text(0.6.0)");
        Eq(UpdateCheck.Text(UpdateCheck.Encode(255, 255, 255)), "255.255.255", "Text(255.255.255)");

        int[] notVersions = {
            0, 1, -1, 259, unchecked((int)0xC0000005), 0x40010004,
            unchecked((int)0xD6000600), 0x57000600, 0x00000600, int.MaxValue, int.MinValue
        };
        foreach (int code in notVersions)
            Assert(UpdateCheck.Text(code) == null, "Text is null for 0x" + code.ToString("X8"));

        Assert(UpdateCheck.Newer(v061, v060), "Newer: 0.6.1 > 0.6.0");
        Assert(UpdateCheck.Newer(UpdateCheck.Encode(0, 10, 0), UpdateCheck.Encode(0, 9, 9)), "Newer: 0.10.0 > 0.9.9");
        Assert(UpdateCheck.Newer(UpdateCheck.Encode(1, 0, 0), UpdateCheck.Encode(0, 255, 255)), "Newer: 1.0.0 > 0.255.255");
        Assert(!UpdateCheck.Newer(v060, v060), "Newer: equal");
        Assert(!UpdateCheck.Newer(v059, v060), "Newer: older");
        Assert(!UpdateCheck.Newer(0, v060), "Newer: latest 0");
        Assert(!UpdateCheck.Newer(unchecked((int)0xC0000005), v060), "Newer: latest 0xC0000005");
        Assert(!UpdateCheck.Newer(0x7FFFFFFF, v060), "Newer: latest 0x7FFFFFFF");
        Assert(!UpdateCheck.Newer(v061, 0), "Newer: own 0");

        Assert(UpdateCheck.Tell(v061, v060, 0), "Tell: (0.6.1, told 0)");
        Assert(!UpdateCheck.Tell(v061, v060, v061), "Tell: (0.6.1, told 0.6.1)");
        Assert(UpdateCheck.Tell(v062, v060, v061), "Tell: (0.6.2, told 0.6.1)");
        Assert(UpdateCheck.Tell(v061, v060, v062), "Tell: (0.6.1, told 0.6.2)");
        Assert(!UpdateCheck.Tell(v060, v060, 0), "Tell: (0.6.0, told 0)");
        Assert(!UpdateCheck.Tell(0, v060, 0), "Tell: (0, told 0)");
        Assert(UpdateCheck.Tell(v061, v060, 0x56FFFFFF), "Tell: (0.6.1, told 0x56FFFFFF)");

        const string when = "05/12/2026 21:14";
        Eq(UpdateCheck.Status(false, false, 0, v060, when),
            "Tự kiểm tra bản mới: đang tắt.", "Status: off");
        Eq(UpdateCheck.Status(true, false, 0, v060, when),
            "Tự kiểm tra bản mới: đang bật, chưa hỏi GitHub lần nào.", "Status: on, never asked");
        Eq(UpdateCheck.Status(true, true, 0, v060, when),
            "Lần hỏi gần nhất (05/12/2026 21:14) không có câu trả lời. vietype sẽ hỏi lại sau một ngày.", "Status: no answer");
        Eq(UpdateCheck.Status(true, true, v060, v060, when),
            "Lần hỏi gần nhất (05/12/2026 21:14): bản mới nhất trên GitHub là 0.6.0, bạn đang dùng bản 0.6.0.", "Status: answered, same");
        Eq(UpdateCheck.Status(true, true, v061, v060, when),
            "Lần hỏi gần nhất (05/12/2026 21:14): bản mới nhất trên GitHub là 0.6.1, bạn đang dùng bản 0.6.0. Bấm \"Mở trang tải về\" để lấy bản mới.",
            "Status: answered, newer");
        Eq(UpdateCheck.Status(true, true, unchecked((int)0xC0000005), v060, when),
            "Lần hỏi gần nhất (05/12/2026 21:14) không có câu trả lời. vietype sẽ hỏi lại sau một ngày.", "Status: crash code is no answer");
    }

    static void ParseVersions()
    {
        Eq(UpdateCheck.ParseVersion("0.6.0"), UpdateCheck.Encode(0, 6, 0), "ParseVersion 0.6.0");
        Eq(UpdateCheck.ParseVersion("1.2.3"), UpdateCheck.Encode(1, 2, 3), "ParseVersion 1.2.3");
        Eq(UpdateCheck.ParseVersion("255.255.255"), UpdateCheck.Encode(255, 255, 255), "ParseVersion 255.255.255");

        string[] bad = {
            "v0.6.0", "0.6", "0.6.0.1", "0.6.0 ", " 0.6.0",
            "0.06.0", "00.6.0", "0.256.0", "0.6.0-beta", "",
            null, "\uFF10.\uFF16.\uFF10", "0.6.x", "999.999.999.9", "1..2", ".1.2", "1.2."
        };
        foreach (string s in bad)
            Eq(UpdateCheck.ParseVersion(s), UpdateCheck.NoAnswer, "ParseVersion rejects \"" + (s ?? "<null>") + "\"");
    }

    static void ParseTags()
    {
        int v061 = UpdateCheck.Encode(0, 6, 1);

        Eq(ParseStr("{\"tag_name\":\"v0.6.1\"}"), v061, "ParseTag plain");
        Eq(ParseStr("{\"tag_name\":\"0.6.1\"}"), v061, "ParseTag no v");
        Eq(ParseStr("{\"tag_name\": \"v0.6.1\"}"), v061, "ParseTag space");
        Eq(ParseStr("{\"tag_name\" :\t\r\n\"v0.6.1\"}"), v061, "ParseTag whitespace");
        Eq(ParseStr("{\"url\":\"x\",\"author\":{\"login\":\"a\"},\"tag_name\":\"v12.34.56\",\"body\":\"\\\"tag_name\\\":\\\"v99.0.0\\\"\"}"),
            UpdateCheck.Encode(12, 34, 56), "ParseTag real release before body");
        Eq(ParseStr("{\"body\":\"\\\"tag_name\\\":\\\"v99.0.0\\\"\",\"tag_name\":\"v0.6.1\"}"),
            v061, "ParseTag escaped tag_name in body first");
        Eq(ParseStr("{\"tag_name\":\"v0.6.1\",\"tag_name\":\"v9.9.9\"}"),
            v061, "ParseTag first of two keys");

        byte[] bomTag = Utf8("{\"tag_name\":\"v0.6.1\"}");
        byte[] withBom = new byte[3 + bomTag.Length];
        withBom[0] = 0xEF; withBom[1] = 0xBB; withBom[2] = 0xBF;
        Array.Copy(bomTag, 0, withBom, 3, bomTag.Length);
        Eq(UpdateCheck.ParseTag(withBom, withBom.Length), v061, "ParseTag with BOM");

        byte[] tailTag = Utf8("\"tag_name\":\"v0.6.1\"");
        byte[] full = new byte[UpdateCheck.MaxBody];
        for (int i = 0; i < full.Length; i++) full[i] = (byte)' ';
        Array.Copy(tailTag, 0, full, full.Length - tailTag.Length, tailTag.Length);
        Eq(UpdateCheck.ParseTag(full, full.Length), v061, "ParseTag at end of 64 KB");
        Eq(UpdateCheck.ParseTag(full, full.Length + 100), v061, "ParseTag length past end");
        Eq(UpdateCheck.ParseTag(full, full.Length - 1), UpdateCheck.NoAnswer, "ParseTag one byte short");

        Eq(ParseStr("<html><body>Sign in to the hotel Wi-Fi \"tag_name\":\"v7.7.7\"</body></html>"),
            UpdateCheck.Encode(7, 7, 7), "ParseTag hotel page with exact key");

        string[] bad = {
            "{\"tag_name\":\"v9.9.9x\",\"tag_name\":\"v0.6.1\"}",
            "{\"tag_name\":\"v0.6\"}",
            "{\"tag_name\":\"v0.6.1.2\"}",
            "{\"tag_name\":\"v0.6.1-beta\"}",
            "{\"tag_name\":\"V0.6.1\"}",
            "{\"tag_name\":\"vv0.6.1\"}",
            "{\"tag_name\":\"v0.6.256\"}",
            "{\"tag_name\":\"v0.6.01\"}",
            "{\"tag_name\":\"v4294967297.0.0\"}",
            "{\"tag_name\":\"v-1.0.0\"}",
            "{\"tag_name\":\"v\uFF11.\uFF12.\uFF13\"}",
            "{\"tag_name\":\"v0.6.1",
            "{\"tag_name\":\"v0.6.",
            "{\"tag_name\":\"v",
            "{\"tag_name\":",
            "{\"tag_name\"",
            "{\"tag_name\":null}",
            "{\"tag_name\":61}",
            "{\"tag_name\":[\"v0.6.1\"]}",
            "{\"tag_name\":\"https://evil.example/v0.6.1\"}",
            "{\"tag_name\":\"v0.6.1\\u0000\"}",
            "{\"tag_name\":\"v0.6.1\0\"}",
            "{\"tag_name\":\"v1.2.3\\n\"}",
            "{\"tag_name\":\"v1.2.3\n\"}",
            "{\"tag_name\":" + new string(' ', 20) + "\"v0.6.1\"}",
            "{\"Tag_Name\":\"v0.6.1\"}",
            "{\"tag_name \":\"v0.6.1\"}",
            "{'tag_name':'v0.6.1'}",
            "tag_name: v0.6.1",
            "",
            "{\"message\":\"API rate limit exceeded for 203.0.113.9.\",\"documentation_url\":\"https://docs.github.com/rest\"}",
            // Audit area 1: escaped quotes inside another JSON key name, attached prefixes,
            // odd whitespace, and malformed version forms.
            "{\"x\\\"tag_name\":\"v9.9.9\"}",
            "{\"x\\\\\\\"tag_name\":\"v9.9.9\"}",
            "prefix\"tag_name\":\"v9.9.9\"",
            "{\"tag_name\":\"v9.9.9\\\"x\"}",
            "{\"tag_name\":\"v01.2.3\"}",
            "{\"tag_name\":\"v1.02.3\"}",
            "{\"tag_name\":\"v+1.2.3\"}",
            "{\"tag_name\"\v:\"v0.6.1\"}",
            "{\"tag_name\"\f:\"v0.6.1\"}",
            "{\"tag_name\":\u00A0\"v0.6.1\"}",
            "{\"tag_name\":\0\"v0.6.1\"}"
        };
        foreach (string s in bad)
            Eq(ParseStr(s), UpdateCheck.NoAnswer, "ParseTag rejects " + s);

        // Audit area 1: an escaped quote at the end of an earlier string value must not
        // shadow the real "tag_name" key that follows.
        Eq(ParseStr("{\"body\":\"x\\\"tag_name\",\"tag_name\":\"v0.6.1\"}"),
            v061, "ParseTag ignores escaped quote at end of prior value");

        // Audit area 1: key split across the 64 KB limit.
        byte[] split = new byte[UpdateCheck.MaxBody];
        for (int i = 0; i < split.Length; i++) split[i] = (byte)' ';
        byte[] splitTag = Utf8("\"tag_name\":\"v0.6.1\"");
        Array.Copy(splitTag, 0, split, split.Length - 6, 6);
        Eq(UpdateCheck.ParseTag(split, split.Length), UpdateCheck.NoAnswer, "ParseTag key split at 64 KB limit");

        byte[] sample = Utf8("{\"tag_name\":\"v0.6.1\"}");
        for (int len = 0; len < 20; len++)
            Eq(UpdateCheck.ParseTag(sample, len), UpdateCheck.NoAnswer, "ParseTag prefix length " + len);
        Eq(UpdateCheck.ParseTag(sample, 20), v061, "ParseTag prefix length 20");

        byte[] zeros = new byte[UpdateCheck.MaxBody];
        Eq(UpdateCheck.ParseTag(zeros, zeros.Length), UpdateCheck.NoAnswer, "ParseTag 64 KB zeros");
        byte[] ffs = new byte[UpdateCheck.MaxBody];
        for (int i = 0; i < ffs.Length; i++) ffs[i] = 0xFF;
        Eq(UpdateCheck.ParseTag(ffs, ffs.Length), UpdateCheck.NoAnswer, "ParseTag 64 KB 0xFF");
        byte[] quotes = new byte[UpdateCheck.MaxBody];
        for (int i = 0; i < quotes.Length; i++) quotes[i] = (byte)'"';
        Eq(UpdateCheck.ParseTag(quotes, quotes.Length), UpdateCheck.NoAnswer, "ParseTag 64 KB quotes");

        Eq(UpdateCheck.ParseTag(null, 10), UpdateCheck.NoAnswer, "ParseTag null buffer");
        Eq(UpdateCheck.ParseTag(sample, 0), UpdateCheck.NoAnswer, "ParseTag length 0");
        Eq(UpdateCheck.ParseTag(sample, -3), UpdateCheck.NoAnswer, "ParseTag length -3");

        // 200,000 buffers of 300 random bytes, every second one with `"tag_name":"v` copied in.
        var rng = new Random(12345);
        byte[] prefix = Utf8("\"tag_name\":\"v");
        byte[] buf = new byte[300];
        int hits = 0;
        for (int i = 0; i < 200000; i++)
        {
            rng.NextBytes(buf);
            if ((i & 1) == 1)
            {
                int at = rng.Next(0, buf.Length - prefix.Length + 1);
                Array.Copy(prefix, 0, buf, at, prefix.Length);
            }
            if (UpdateCheck.ParseTag(buf, buf.Length) != UpdateCheck.NoAnswer) hits++;
        }
        Eq(hits, 0, "ParseTag 200,000 random buffers");
    }

    public static void Run(ref int p, ref int f)
    {
        passed = 0;
        failed = 0;
        Schedule();
        Versions();
        ParseVersions();
        ParseTags();
        Console.WriteLine("update check: {0} checks", passed + failed);
        p += passed;
        f += failed;
    }
}
