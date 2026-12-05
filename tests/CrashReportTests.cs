// The crash report (roadmap R2) must hold nothing the user typed (decision D2). These tests
// build reports from errors that carry a marked word in every place where an error can carry
// text, and look for the mark. They also hold every line of a report to a fixed form, so a
// new kind of line cannot come in without a change here.
// They call CrashReport.Build, which makes the text. Nothing is written to disk.

using System;
using System.Collections.Generic;
using System.Runtime.CompilerServices;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using Vietype;

static class CrashReportTests
{
    static int passed, failed;
    const string Mark = "ZQXJ";
    const string Typed = "ZQXJ mật khẩu \"của tôi\" C:\\Users\\ZQXJ\\thư.txt";

    static void Assert(bool cond, string label)
    {
        if (cond) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL crash report: {0}", label);
    }

    sealed class Loud<T> : Exception
    {
        public Loud(string text) : base(text) { }
        public override string ToString() { return Typed; }
        public override string StackTrace { get { return Typed; } }
        public override string Source { get { return Typed; } set { } }
        public override string HelpLink { get { return Typed; } set { } }
    }

    static int calls;

    // Not inlined and not a tail call, so that each call is a method on the stack.
    [MethodImpl(MethodImplOptions.NoInlining)]
    static void Deep(int n, Exception inner)
    {
        if (n > 0) { Deep(n - 1, inner); calls++; return; }
        var e = new InvalidOperationException("the word was '" + Typed + "'", inner);
        e.Data[Typed] = Typed;
        e.Data["word"] = Typed;
        throw e;
    }

    // Long names, as compiler-made types have them, so that a report reaches its limit.
    static class ATypeWithAVeryLongNameThatFillsTheLinesOfAReportAsTheNamesOfCompilerMadeTypesDoInRealStackTraces
    {
        [MethodImpl(MethodImplOptions.NoInlining)]
        public static void AMethodWithALongNameOfItsOwnThatIsOnTheStackManyTimes(int n, Exception inner)
        {
            if (n > 0) { AMethodWithALongNameOfItsOwnThatIsOnTheStackManyTimes(n - 1, inner); calls++; return; }
            throw new InvalidOperationException(Typed, inner);
        }
    }

    static Exception ThrownLong(int depth, Exception inner)
    {
        try { ATypeWithAVeryLongNameThatFillsTheLinesOfAReportAsTheNamesOfCompilerMadeTypesDoInRealStackTraces.AMethodWithALongNameOfItsOwnThatIsOnTheStackManyTimes(depth, inner); }
        catch (Exception e) { return e; }
        return null;
    }

    // An error that was thrown, so it has a stack, with the mark in all its texts.
    static Exception Thrown(int depth, Exception inner)
    {
        try { Deep(depth, inner); }
        catch (Exception e) { return e; }
        return null;
    }

    static Exception ThrownOf(Func<Exception> make)
    {
        try { throw make(); }
        catch (Exception e) { return e; }
    }

    const string Name = @"[A-Za-z0-9._+<>`$|,?-]+";
    static readonly Regex[] Lines =
    {
        new Regex(@"^vietype crash report$"),
        new Regex(@"^version: " + Name + "$"),
        new Regex(@"^windows: \d+\.\d+\.\d+\.\d+, (64|32)-bit, (64|32)-bit process$"),
        new Regex(@"^time: \d{4}-\d\d-\d\d \d\d:\d\d:\d\d UTC$"),
        new Regex(@"^ran: \d+ s$"),
        new Regex(@"^where: (start|ui thread|another thread|task|menu command|shortcut editor|hook|unknown)$"),
        new Regex(@"^ends the app: (yes|no)$"),
        new Regex(@"^(error|caused by): " + Name + @", code 0x[0-9a-f]{8}(, win32 -?\d+)?$"),
        new Regex(@"^error: none given$"),
        new Regex(@"^  at " + Name + @"( \+0x[0-9a-f]+)?$"),
        new Regex(@"^  \(no stack\)$"),
        new Regex(@"^  \(\d+ more\)$"),
        new Regex(@"^\(cut\)$"),
    };

    // Every line has one of the fixed forms, every character is printable ASCII, and the
    // mark is nowhere.
    static void Clean(string report, string label)
    {
        Assert(report.IndexOf(Mark, StringComparison.OrdinalIgnoreCase) < 0, label + ": the marked word is not in the report");
        bool ascii = true;
        foreach (char c in report) if (c != '\r' && c != '\n' && (c < ' ' || c > '~')) ascii = false;
        Assert(ascii, label + ": printable ASCII only");
        string bad = null;
        string[] lines = report.Split(new[] { "\r\n" }, StringSplitOptions.None);
        for (int i = 0; i < lines.Length; i++)
        {
            if (lines[i].Length == 0 && i == lines.Length - 1) continue;
            bool ok = false;
            // The line where the report was cut can be any front part of a line.
            if (i + 2 < lines.Length && lines[i + 1] == "(cut)") ok = true;
            foreach (Regex r in Lines) if (r.IsMatch(lines[i])) ok = true;
            if (!ok && bad == null) bad = lines[i];
        }
        Assert(bad == null, label + ": every line has a known form, but: \"" + bad + "\"");
        Assert(report.Length <= CrashReport.MaxChars + 10, label + ": at most " + CrashReport.MaxChars + " characters, got " + report.Length);
    }

    static string Build(Exception e, int place, bool ends)
    {
        return CrashReport.Build(e, place, ends, "0.5.0", 83500);
    }

    static void MarkedTexts()
    {
        Exception inner = ThrownOf(() => new ArgumentOutOfRangeException(Typed, Typed, Typed));
        string r = Build(Thrown(3, inner), CrashReport.OnUiThread, true);
        Clean(r, "message, data and inner error");
        Assert(r.Contains("error: System.InvalidOperationException, code 0x80131509\r\n"), "the type and code of the error are there");
        Assert(r.Contains("caused by: System.ArgumentOutOfRangeException, code 0x80131502\r\n"), "the type and code of its cause are there");
        Assert(r.Contains("  at CrashReportTests.Deep +0x"), "the method that threw is there, with an offset");
        Assert(r.Contains("version: 0.5.0\r\n") && r.Contains("ran: 83 s\r\n") && r.Contains("where: ui thread\r\n") &&
            r.Contains("ends the app: yes\r\n"), "version, run time, place and end are there");

        Clean(Build(ThrownOf(() => new System.IO.FileNotFoundException(Typed, Typed)), CrashReport.InCommand, false), "file name of a file error");
        Clean(Build(ThrownOf(() => new System.IO.DirectoryNotFoundException(Typed)), CrashReport.InCommand, false), "path of a folder error");
        Clean(Build(ThrownOf(() => new ObjectDisposedException(Typed, Typed)), CrashReport.InDialog, false), "object name");
        Clean(Build(ThrownOf(() => new ArgumentException(Typed, Typed)), CrashReport.InDialog, false), "parameter name");
        Clean(Build(ThrownOf(() => new FormatException(Typed)), CrashReport.OnOtherThread, true), "format error");
        Clean(Build(ThrownOf(() => new KeyNotFoundException(Typed)), CrashReport.OnOtherThread, true), "key error");
        Clean(Build(ThrownOf(() => new System.Security.SecurityException(Typed)), CrashReport.AtStart, true), "security error");
        Clean(Build(new Exception(Typed), CrashReport.AtStart, true), "an error that was never thrown");

        // An error type that answers every text question with the typed text.
        r = Build(ThrownOf(() => new Loud<string>(Typed)), CrashReport.OnUiThread, true);
        Clean(r, "an error type with texts of its own");
        Assert(r.Contains("error: CrashReportTests+Loud`1, code 0x"), "a generic type is named without its arguments");

        var win = ThrownOf(() => new System.ComponentModel.Win32Exception(1404, Typed));
        r = Build(win, CrashReport.AtStart, true);
        Clean(r, "a Win32 error");
        Assert(r.Contains("error: System.ComponentModel.Win32Exception, code 0x80004005, win32 1404\r\n"), "the Win32 code is there");
        Assert(r.Contains("where: start\r\n"), "the place is there");

        // What a task hands over: an AggregateException around the error.
        var t = Task.Factory.StartNew(delegate { throw new InvalidOperationException(Typed); });
        Exception agg = null;
        try { t.Wait(); } catch (AggregateException e) { agg = e; }
        r = Build(agg, CrashReport.InTask, false);
        Clean(r, "a task error");
        Assert(r.Contains("error: System.AggregateException") && r.Contains("caused by: System.InvalidOperationException"),
            "a task error names the error inside");
        Assert(r.Contains("where: task\r\n") && r.Contains("ends the app: no\r\n"), "place and end of a task error");

        r = Build(Thrown(2, null), CrashReport.InHook, false);
        Clean(r, "a hook error");
        Assert(r.Contains("where: hook\r\n") && r.Contains("ends the app: no\r\n"), "place and end of a hook error");
    }

    static void Limits()
    {
        // Five errors deep, each with a stack of more than 40 methods.
        Exception e = null;
        for (int i = 0; i < 5; i++) e = Thrown(60, e);
        string r = Build(e, CrashReport.OnOtherThread, true);
        Clean(r, "four long stacks");
        Assert(!r.Contains("(cut)"), "four stacks with short names fit");
        e = null;
        for (int i = 0; i < 5; i++) e = ThrownLong(60, e);
        r = Build(e, CrashReport.OnOtherThread, true);
        Clean(r, "a long report");
        Assert(r.EndsWith("\r\n(cut)\r\n"), "a long report says that it was cut");
        Assert(r.Length <= CrashReport.MaxChars + 10, "a long report keeps to the limit");

        e = Thrown(60, null);
        r = Build(e, CrashReport.OnOtherThread, true);
        int at = Regex.Matches(r, @"\r\n  at ").Count;
        Assert(at == CrashReport.MaxFrames, "at most " + CrashReport.MaxFrames + " methods of one stack, got " + at);
        Assert(Regex.IsMatch(r, @"\r\n  \(\d+ more\)\r\n"), "and a count of the rest");

        e = null;
        for (int i = 0; i < 6; i++) e = Thrown(0, e);
        r = Build(e, CrashReport.OnOtherThread, true);
        Assert(Regex.Matches(r, @"\r\ncaused by: ").Count == CrashReport.MaxCauses, "at most " + CrashReport.MaxCauses + " causes");

        r = Build(null, CrashReport.OnOtherThread, true);
        Clean(r, "no error given");
        Assert(r.Contains("error: none given\r\n"), "no error given: the report says so");
        Clean(Build(new Exception(), 99, true), "a place that does not exist");
        Assert(Build(new Exception(), 99, true).Contains("where: unknown\r\n"), "a place that does not exist is unknown");
        Assert(Build(new Exception(), -1, true).Contains("where: unknown\r\n"), "a negative place is unknown");
    }

    static void Names()
    {
        Assert(CrashReport.Clean("Vietype.KeyboardHook.OnKey") == "Vietype.KeyboardHook.OnKey", "a plain name stays");
        Assert(CrashReport.Clean("<Main>b__0`1+c$x|y,z-w") == "<Main>b__0`1+c$x|y,z-w", "the characters of compiler-made names stay");
        Assert(CrashReport.Clean("mật khẩu") == "m?t?kh?u", "letters outside ASCII and spaces go");
        Assert(CrashReport.Clean("a\"b'c\\d/e:f(g)h=i;j\r\nk\tl") == "a?b?c?d?e?f?g?h?i?j??k?l", "quotes, slashes, brackets and line ends go");
        Assert(CrashReport.Clean("List`1[[System.String, mscorlib]]") == "List`1", "type arguments are cut");
        Assert(CrashReport.Clean(null) == "?", "no name is a question mark");
        Assert(CrashReport.Clean("") == "", "an empty name stays empty");
        Assert(CrashReport.Clean(new string('a', 500)).Length == CrashReport.MaxName, "a name is at most " + CrashReport.MaxName + " characters");
        string r = CrashReport.Build(new Exception(), CrashReport.AtStart, true, "0.5.0\r\nerror: " + Typed, 0);
        Assert(r.Split(new[] { "\r\n" }, StringSplitOptions.None)[1].StartsWith("version: 0.5.0??error??"), "a version text cannot start a line of its own");
    }

    // Found by the audit of 2026-12-05. None of them could leak a typed word.
    static void Audit()
    {
        string r = CrashReport.Build(new Exception(), CrashReport.AtStart, true, "0.5.0", -2500);
        Assert(r.Contains("\r\nran: 0 s\r\n"), "a negative run time is written as 0 s");

        // A culture whose minus sign is not ASCII must not reach the report.
        var saved = System.Threading.Thread.CurrentThread.CurrentCulture;
        try
        {
            var odd = (System.Globalization.CultureInfo)System.Globalization.CultureInfo.InvariantCulture.Clone();
            odd.NumberFormat.NegativeSign = "−";
            System.Threading.Thread.CurrentThread.CurrentCulture = odd;
            r = CrashReport.Build(new System.ComponentModel.Win32Exception(-5), CrashReport.AtStart, true, "0.5.0", 0);
        }
        finally { System.Threading.Thread.CurrentThread.CurrentCulture = saved; }
        Assert(r.Contains(", win32 -5\r\n"), "a negative Windows error code has an ASCII minus sign");
        bool ascii = true;
        foreach (char c in r) if (c > 127) ascii = false;
        Assert(ascii, "a report under an odd culture is ASCII");

        // The cut at 6,000 characters lands at every place in a line for one of these
        // versions, also between CR and LF.
        Exception e = null;
        for (int i = 0; i < 5; i++) e = ThrownLong(60, e);
        bool loneCr = false, cut = true;
        for (int k = 0; k < 200; k++)
        {
            r = CrashReport.Build(e, CrashReport.OnOtherThread, true, new string('9', k), 0);
            if (Regex.IsMatch(r, "\r(?!\n)")) loneCr = true;
            if (!r.EndsWith("\r\n(cut)\r\n")) cut = false;
        }
        Assert(cut, "every long report says that it was cut");
        Assert(!loneCr, "the cut leaves no CR without its LF");
    }

    public static void Run(ref int p, ref int f)
    {
        MarkedTexts();
        Limits();
        Names();
        Audit();
        Console.WriteLine("crash report: {0} checks", passed + failed);
        p += passed;
        f += failed;
    }
}
