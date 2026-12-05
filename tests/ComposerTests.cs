// Composer tests: types whole lines through the same word logic the app runs and checks the
// text an editor would end up with. A small hand-made model keeps the results predictable;
// eval\Eval.cs runs the real tables.
// Keys: letters and digits as typed, ' ' Space, '\n' Enter, '.' a sentence mark, '\'' the
// apostrophe, '@' any other punctuation key, '<' Backspace, '^' Shift tapped twice (flip).

using System;
using System.Collections.Generic;
using System.Text;
using Vietype;

static class ComposerTests
{
    static int passed, failed;

    static LangModel SmallModel()
    {
        var en = new Dictionary<string, float> {
            { "test", 5.19f }, { "the", 7.7f }, { "best", 5.5f }, { "part", 5.4f }, { "of", 7.4f },
            { "is", 7.2f }, { "hair", 5.08f }, { "my", 6.6f }, { "mix", 4.8f }, { "this", 7.0f },
            { "now", 6.18f }, { "windows", 4.5f }, { "tool", 5.0f }, { "too", 5.95f },
            { "off", 5.93f }, { "as", 6.77f }, { "ass", 5.0f }, { "pass", 5.3f }, { "pas", 3.0f },
            { "his", 6.51f }, { "hiss", 3.05f }, { "ij", 2.61f }, { "hats", 4.2f },
            { "we", 6.9f }, { "should", 5.9f }, { "try", 5.6f }, { "buns", 3.4f }, { "char", 3.5f },
            { "near", 5.2f }, { "are", 6.9f }, { "hot", 5.3f },
            { "paf", 2.42f }, { "memes", 3.6f }, { "legs", 4.5f }, { "zoo", 4.14f }, { "dd", 3.68f } };
        var vi = new Dictionary<string, float> {
            { "em", 6.5f }, { "anh", 6.5f }, { "lại", 6.3f }, { "hải", 5.3f }, { "tết", 4.5f },
            { "mĩ", 4.6f }, { "không", 6.8f }, { "đi", 6.5f }, { "nhé", 5.0f }, { "thử", 5.2f },
            { "tôi", 6.5f }, { "ị", 3.09f }, { "hát", 5.5f }, { "thích", 5.5f },
            { "bún", 3.9f }, { "chả", 4.7f }, { "í", 3.65f }, { "vô", 5.6f }, { "đ", 4.54f } };
        return new LangModel(en, vi, new HashSet<string> { "bún chả" });
    }

    static Composer New(bool withModel)
    {
        var c = new Composer();
        c.Shortcuts = Features.DefaultShortcuts();
        if (withModel) c.Model = SmallModel();
        return c;
    }

    static void Apply(StringBuilder text, Edit e)
    {
        if (e == null) return;
        text.Length -= e.Backspaces;
        text.Append(e.Text);
    }

    internal static string Type(Composer c, string keys)
    {
        var text = new StringBuilder();
        foreach (char k in keys)
        {
            if (k == ' ' || k == '\n' || k == '.' || k == '@' || k == '\'')
            {
                Apply(text, c.WordEnd(k == '@' ? '#' : k));
                text.Append(k);
            }
            else if (k == '<')
            {
                Edit e = c.Backspace();
                if (e != null) Apply(text, e);
                else if (text.Length > 0) text.Length--;
            }
            else if (k == '^')
            {
                Apply(text, c.Flip());
            }
            else
            {
                Edit e = c.Letter(k);
                if (e == null) text.Append(k); else Apply(text, e);
            }
        }
        return text.ToString();
    }

    // What 70 presses of "a" show: the first 64 keys compose, the rest go through as typed.
    static string LongA()
    {
        var c = New(true);
        var text = new StringBuilder();
        for (int i = 0; i < 64; i++)
        {
            Edit e = c.Letter('a');
            if (e == null) text.Append('a'); else Apply(text, e);
        }
        return text + "aaaaaa";
    }

    static void Check(string name, string keys, string expected, bool withModel)
    {
        string got = Type(New(withModel), keys);
        if (got == expected) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL composer {0}: \"{1}\" gave \"{2}\", expected \"{3}\"",
            name, keys.Replace("\n", "\\n"), got.Replace("\n", "\\n"), expected.Replace("\n", "\\n"));
    }

    public static void Run(ref int totalPassed, ref int totalFailed)
    {
        // Detection with context
        Check("English word in Vietnamese line", "em test laij ", "em test lại ", true);
        Check("Vietnamese word in English line", "the best part of Teets ", "the best part of Tết ", true);
        Check("English line keeps English", "my hair is ", "my hair is ", true);
        Check("next word fixes the previous one", "hair of ", "hair of ", true);
        Check("Vietnamese context wins a close call", "em mix ", "em mĩ ", true);
        Check("no context needed", "khoong ", "không ", true);

        // Chat spelling, v0.4.0. Each line failed on public comments with v0.3.9.
        Check("slang beats a rare table entry", "em paf ", "em pà ", true);
        Check("a common word still beats slang", "em pass ", "em pass ", true);
        Check("particle after Vietnamese words", "em ddi is ", "em đi í ", true);
        Check("the same keys in an English line", "this is ", "this is ", true);
        Check("z for v", "em zaayj ", "em zậy ", true);
        Check("zô after Vietnamese, not zoo", "em zoo ", "em zô ", true);
        Check("zoo after English", "the zoo ", "the zoo ", true);
        Check("drawn-out letter is shown while typed", "owiii", "ơiii", true);
        Check("drawn-out letter stays", "em owiii ", "em ơiii ", true);
        Check("drawn-out a is not a circumflex", "em nhaa ", "em nhaa ", true);
        Check("chat final shows the keys while typed", "em khoks", "em khoks", true);
        Check("chat final gets its tone at the space", "em khoks ", "em khók ", true);
        Check("chat final, tone typed first", "em khosk ", "em khók ", true);
        Check("English plural keeps its keys", "em legs ", "em legs ", true);
        Check("chat vowel group", "em tooy ", "em tôy ", true);
        Check("dd starts no English word", "em ddki ", "em đki ", true);
        Check("short form with dd", "gdd ", "gđ ", true);
        Check("a lone đ beats the table's dd", "em ddi dd ", "em đi đ ", true);
        Check("price", "10dd ", "10đ ", true);
        Check("split vowel is English", "em memes ", "em memes ", true);
        Check("split vowel with no English word", "em thongo ", "em thông ", true);
        Check("w short form in an English line", "the hw ", "the hw ", true);
        Check("w for ư in a Vietnamese line", "em thw ", "em thư ", true);
        Check("short forms do not make a line English", "k k k k em ddi is ", "k k k k em đi í ", true);

        // v0.4.1, from the second audit
        Check("dz keeps its d", "em dzad ", "em dzad ", true);
        Check("dz keeps its d after a vowel mark", "em dzood ", "em dzood ", true);
        Check("one stroke in a word", "em ddcdd ", "em đcdd ", true);
        Check("drawn-out gì", "em gifii ", "em gìii ", true);
        Check("horn with a chat final", "em dduowkj ", "em đượk ", true);
        Check("tone before a chat final", "em hoafk ", "em hoàk ", true);
        Check("two-letter English short form", "the best ux ", "the best ux ", true);
        Check("ox and ax in an English line", "the best ox ", "the best ox ", true);
        Check("hex number in an English line", "the best 0xdd ", "the best 0xdd ", true);
        Check("vdd in an English line", "the best vdd ", "the best vdd ", true);
        Check("price in an English line", "the best 10dd ", "the best 10dd ", true);
        Check("price in a Vietnamese line", "em ddi 10dd ", "em đi 10đ ", true);
        Check("zô still wins after Vietnamese", "em ddi zoo ", "em đi zô ", true);
        Check("zoo still wins after English", "the best zoo ", "the best zoo ", true);

        // Flip
        Check("flip the word being typed", "tes^t ", "test ", true);
        Check("flip back the word being typed", "tes^^t ", "tét ", true);
        Check("flip the last word", "em mix ^", "em mix ", true);
        Check("flip the last word twice", "em mix ^^", "em mĩ ", true);
        Check("no flip after Enter", "em mix\n^", "em mĩ\n", true);
        Check("no flip after punctuation", "em mix.^", "em mĩ.", true);
        Check("no flip on a plain word", "em ^", "em ", true);

        // Shortcuts, Backspace and the plain rule
        Check("shortcut", "ko ", "không ", true);
        Check("shortcut beats detection", "dc bn ", "được bạn ", true);
        Check("edited word stays as shown", "hoaf<an ", "hoàn ", true);
        Check("no model: invalid word restored", "windows ", "windows ", false);
        Check("no model: valid syllable kept", "test ", "tét ", false);
        Check("punctuation ends a word", "windows.", "windows.", true);

        // The screen stays: an undo is kept, and an impossible syllable shows the keys at once
        Check("impossible syllable shows the keys at once", "tool", "tool", true);
        Check("and stays at the space", "tool ", "tool ", true);
        Check("undo is kept at the space", "toool ", "tool ", true);
        Check("undo of a circumflex is kept", "tooo ", "too ", true);
        Check("Vietnamese still composes", "tooi ", "tôi ", true);
        Check("consonant cluster types plain", "class", "class", true);
        Check("keys win when they spell a common word", "off ", "off ", true);
        Check("keys win over a rarer shown word", "pass ", "pass ", true);
        Check("keys win in a close call", "ass ", "ass ", true);
        Check("shown word wins when far more common", "hiss ", "his ", true);
        Check("Backspace goes back to composing", "tool<i ", "tôi ", true);
        Check("Backspace on plain keys", "tol<i ", "toi ", true);
        Check("flip brings the Vietnamese form back", "tool^", "tôl", true);
        Check("and it stays at the space", "tool^ ", "tôl ", true);
        Check("chat short form with đ", "ddc ", "đc ", true);
        Check("short form then a word", "ddc em ", "đc em ", true);
        Check("no model: keys shown at once", "tool ", "tool ", false);
        Check("rare two-letter English entry is ignored", "the ij ", "the ị ", true);
        Check("common two-letter English word still counts", "the of ", "the of ", true);

        // The whole line decides a word that is real in both languages
        Check("alone, the more common word wins", "hats ", "hát ", true);
        Check("English line keeps the English plural", "the best hats ", "the best hats ", true);
        Check("one grammar word is enough", "my hats ", "my hats ", true);
        Check("Vietnamese line keeps the Vietnamese word", "em thichs hats ", "em thích hát ", true);
        Check("the next word fixes the first word", "hats of ", "hats of ", true);
        Check("Enter starts a new line", "the best part\nhats ", "the best part\nhát ", true);

        // A known Vietnamese pair stays together inside an English line
        Check("pair in an English line", "we should try buns char ", "we should try bún chả ", true);
        Check("pair survives the next English word", "we should try buns char near ", "we should try bún chả near ", true);
        Check("half a pair follows the line", "we should try buns ", "we should try buns ", true);
        Check("English words after the first half", "the buns are hot ", "the buns are hot ", true);

        // Shortcuts fire only for a word of its own, so addresses and passwords stay as typed
        Check("shortcut at a sentence mark", "ddi ko.", "đi không.", true);
        Check("shortcut at Enter", "ko\n", "không\n", true);
        Check("no shortcut before a symbol", "Ng@123456\n", "Ng@123456\n", true);
        Check("no shortcut after a symbol", "the@vn ", "the@vn ", true);
        Check("no shortcut inside an address", "the.vn\n", "the.vn\n", true);
        Check("no shortcut after two dots", "the..vn ", "the..vn ", true);
        Check("shortcut again after a space", "the. vn ", "the. Việt Nam ", true);
        Check("shortcut again after Enter", "the.\nvn ", "the.\nViệt Nam ", true);

        // A word past 64 keys is not tracked, and the next word works as usual
        string run = new string('x', 80);
        Check("very long word goes through", run + " ", run + " ", true);
        Check("word after a very long word", run + " tooi ", run + " tôi ", true);
        Check("long word then Backspace and flip", run + "<^ ", run.Substring(1) + " ", true);
        Check("long Telex run stops composing", new string('a', 70) + " ", LongA() + " ", true);

        // What the user chose stays chosen
        Check("a flip survives the next word", "em mix ^laij ", "em mix lại ", true);
        Check("a flip to Vietnamese survives the next word", "the best hats ^are ", "the best hát are ", true);
        Check("an undo can be flipped after the space", "hiss ^", "hiss ", true);
        Check("and flipped back", "hiss ^^", "his ", true);
        Check("an undo survives the next word", "hiss of ", "his of ", true);
        Check("a short form can be flipped after the space", "ddc ^", "ddc ", true);
        Check("a flip in an undo word goes to the keys", "toool^", "toool", true);
        Check("and back to the shown word", "toool^^", "tool", true);
        Check("Backspace out of an undo word composes again", "toool<<oi ", "tôi ", true);

        // English contractions
        Check("hasn't is English", "hasn't ", "hasn't ", true);
        Check("didn't is English", "didn't ", "didn't ", true);
        Check("isn't is English", "the best isn't ", "the best isn't ", true);
        Check("no shortcut before an apostrophe", "ng's ", "ng's ", true);

        var vni = New(true);
        vni.Method = InputMethod.Vni;
        string digit = Type(vni, "a11 d99 ta11 ");
        if (digit == "a1 d9 ta1 ") passed++;
        else { failed++; Console.WriteLine("FAIL composer VNI doubled digit: got \"{0}\"", digit); }

        var custom = New(true);
        custom.Shortcuts = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase) { { "as", "ánh sáng" }, { "bc", "bún" } };
        string flipped = Type(custom, "as as^ ");
        if (flipped == "ánh sáng as ") passed++;
        else { failed++; Console.WriteLine("FAIL composer flipped word is not a shortcut: got \"{0}\"", flipped); }
        var paired = New(true);
        paired.Shortcuts = custom.Shortcuts;
        string pair = Type(paired, "we should try bc char ");
        if (pair == "we should try bún chả ") passed++;
        else { failed++; Console.WriteLine("FAIL composer pair after a shortcut: got \"{0}\"", pair); }

        // A shortcut fires at the end of the word, never on a shorter shortcut inside a longer
        // one (VietTelex #87: "/h" fired before "/h3" was typed).
        var nested = New(false);
        nested.Shortcuts = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase) { { "/h", "xin chào" }, { "/h3", "ba" } };
        string longer = Type(nested, "/h3 /h /h3x ");
        if (longer == "ba xin chào /h3x ") passed++;
        else { failed++; Console.WriteLine("FAIL composer shortcut inside a longer one: got \"{0}\"", longer); }

        var plain = New(true);
        plain.AutoDetect = false;
        string shown = Type(plain, "tool ");
        if (shown == "tôl ") passed++;
        else { failed++; Console.WriteLine("FAIL composer detection off, no instant restore: got \"{0}\"", shown); }

        var off = New(true);
        off.AutoDetect = false;
        string got = Type(off, "test ");
        if (got == "tét ") passed++;
        else { failed++; Console.WriteLine("FAIL composer detection off: got \"{0}\"", got); }

        totalPassed += passed;
        totalFailed += failed;
    }
}
