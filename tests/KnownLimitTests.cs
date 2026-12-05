// Known limits: lines that the app types wrong today, typed through the Composer with the
// tables the app ships. Each case holds today's output and the output a user wants. Today's
// output passes. Any other output fails, so a change to detection cannot fix or move one of
// these without someone noticing. When a fix makes a case give the wanted output, move the
// case to the normal tests and drop its line from "Known limits" in README.md.
// Keys as in ComposerTests: ' ' Space, '\'' the apostrophe.

using System;
using Vietype;

static class KnownLimitTests
{
    static int passed, failed, pinned;
    static LangModel model;

    static string Type(string keys)
    {
        var c = new Composer();
        c.Shortcuts = Features.DefaultShortcuts();
        c.Model = model;
        return ComposerTests.Type(c, keys);
    }

    static void Limit(string keys, string today, string wanted, string why)
    {
        string got = Type(keys);
        if (got == today) { passed++; pinned++; return; }
        failed++;
        if (got == wanted)
            Console.WriteLine("FAIL known limit fixed: \"{0}\" now gives \"{1}\" ({2}). Move it to the normal tests and drop it from Known limits in README.md.", keys, got, why);
        else
            Console.WriteLine("FAIL known limit changed: \"{0}\" gave \"{1}\", was \"{2}\", wanted \"{3}\" ({4})", keys, got, today, wanted, why);
    }

    static void Right(string keys, string expected)
    {
        string got = Type(keys);
        if (got == expected) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL real tables: \"{0}\" gave \"{1}\", expected \"{2}\"", keys, got, expected);
    }

    public static void Run(ref int totalPassed, ref int totalFailed)
    {
        model = LangModel.FromResource();
        if (model == null) { totalFailed++; Console.WriteLine("FAIL known limits: the tables did not load"); return; }

        // A tone key reaches back over a last letter typed three times or more. Twice is
        // English spelling too ("apps", "butts", "iris"), so it stays as typed.
        Limit("ruiif ", "ruiif ", "rùii ", "tone key after a letter typed twice");
        // A number in front of a word is not part of it. The rest is then judged as any word,
        // and "morow" alone already gives "mở".
        Limit("2morow ", "2mở ", "2morow ", "English number word whose rest is a Vietnamese word");
        // Chat Vietnamese writes "zô" and "qá", so an English word with z or q can turn
        // Vietnamese alone or after one unknown word.
        Limit("zoo ", "zô ", "zoo ", "z word alone");
        Limit("the qas ", "the qá ", "the qas ", "q word after an unknown word");
        // While the word is typed it shows marks, until the space decides.
        Limit("zero", "zẻo", "zero", "marks shown while typing");
        // A lone interjection that is also an English word.
        Limit("er ", "er ", "ẻ ", "interjection that is an English word");
        // A word real in both languages follows the line.
        Limit("I want to hats ", "I want to hats ", "I want to hát ", "Vietnamese word in an English line");
        Limit("em mix nhajc ", "em mĩ nhạc ", "em mix nhạc ", "English word in a Vietnamese line");

        // Listed as a limit until 2026-12-05, and right on v0.4.8.
        Right("there's ", "there's ");

        // Limits until W3.
        Right("ruiiif ", "rùiii ");
        Right("em lawmmms ", "em lắmmm ");
        Right("henggggf ", "hèngggg ");
        Right("100cur ", "100củ ");
        Right("5trieeuj ", "5triệu ");
        Right("em cos 2dduwas ", "em có 2đứa ");
        // English words that the two rules must leave alone.
        Right("apps ", "apps ");
        Right("the approach ", "the approach ");
        Right("iris ", "iris ");
        Right("20mins ", "20mins ");
        Right("see you 2day ", "see you 2day ");
        Right("the 1st 3days ", "the 1st 3days ");
        Right("10dd ", "10đ ");
        Right("the best 10dd ", "the best 10dd ");

        Console.WriteLine("known limits: {0} pinned", pinned);
        totalPassed += passed;
        totalFailed += failed;
    }
}
