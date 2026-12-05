// The hook check (roadmap R1): when HookWatch says to put the hooks in again. The class has
// no clock and no Win32 call, so the tests pass the times. All times are milliseconds.

using System;
using System.Collections.Generic;
using Vietype;

static class HookWatchTests
{
    static int passed, failed;

    static void Assert(bool cond, string label)
    {
        if (cond) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL hook check: {0}", label);
    }

    static void Eq(int got, int expected, string label)
    {
        if (got == expected) { passed++; return; }
        failed++;
        Console.WriteLine("FAIL hook check: {0}: got {1}, expected {2}", label, got, expected);
    }

    // The app as the check sees it: a timer, two hook stamps, and what KeyboardHook.Reinstall
    // does to them. Input that no hook sees arrives 50 ms before every tick from unseenFrom on.
    sealed class World
    {
        public readonly HookWatch Watch = new HookWatch();
        public int Now, Key, Mouse, Input;
        public bool OldHooksGone;
        public readonly List<int> Alarms = new List<int>();
        public readonly List<int> Reasons = new List<int>();

        public World(int start)
        {
            Now = Key = Mouse = Input = start;
            Watch.Started(start);
        }

        public int Tick(int step)
        {
            Now = unchecked(Now + step);
            int why = Watch.Tick(Now, Input, Key, Mouse);
            if (why != HookWatch.None)
            {
                Alarms.Add(Now);
                Reasons.Add(why);
                Key = Mouse = Now;
                Watch.Installed(Now, why, OldHooksGone);
            }
            return why;
        }

        // A tick with input 50 ms before it that no hook saw.
        public int TickUnseen(int step)
        {
            Input = unchecked(Now + step - 50);
            return Tick(step);
        }

        public void SeenKey(int ago) { Key = Input = unchecked(Now - ago); }
        public void UnseenInput(int ago) { Input = unchecked(Now - ago); }
    }

    static void Quiet()
    {
        var w = new World(5000);
        bool any = false;
        for (int i = 0; i < 600; i++)
        {
            if (i % 3 == 0) { w.Now += 400; w.SeenKey(0); w.Now -= 400; }
            if (w.Tick(1000) != HookWatch.None) any = true;
        }
        Assert(!any, "ten minutes of typing that the hooks see gives no alarm");

        // The mouse hook alone sees the input.
        w = new World(5000);
        any = false;
        for (int i = 0; i < 60; i++)
        {
            w.Mouse = w.Input = w.Now + 900;
            if (w.Tick(1000) != HookWatch.None) any = true;
        }
        Assert(!any, "input that only the mouse hook sees gives no alarm");

        // No input at all for an hour: only the refresh, never an alarm.
        w = new World(5000);
        for (int i = 0; i < 3600; i++) w.Tick(1000);
        Assert(!w.Reasons.Contains(HookWatch.Unseen) && !w.Reasons.Contains(HookWatch.Stalled),
            "an hour with no input gives no alarm");
    }

    static void Unseen()
    {
        // Windows saw a key 500 ms before the tick and the hook call has not come yet.
        var w = new World(0);
        w.Tick(1000);
        w.UnseenInput(-500);          // at 1500
        Eq(w.Tick(1000), HookWatch.None, "one tick with unseen input is not enough");
        Eq(w.Tick(1000), HookWatch.Unseen, "the same input, still unseen at the next tick, is an alarm");
        Eq(w.Alarms[0], 3000, "the alarm comes at the second tick after the input");

        // The call was only on its way: it arrives before the second tick.
        w = new World(0);
        w.Tick(1000);
        w.UnseenInput(-500);
        Eq(w.Tick(1000), HookWatch.None, "a call on its way: first tick");
        w.Key = 1500;
        Eq(w.Tick(1000), HookWatch.None, "a call on its way: it arrived, no alarm");
        Eq(w.Tick(1000), HookWatch.None, "a call on its way: and none later");

        // New unseen input at every tick: the input noted first is what counts.
        w = new World(0);
        w.Tick(1000);
        w.Now = 1950; w.UnseenInput(0); w.Now = 1000;
        w.Tick(1000);
        w.Now = 2950; w.UnseenInput(0); w.Now = 2000;
        Eq(w.Tick(1000), HookWatch.Unseen, "unseen input that goes on is an alarm at the second tick");

        // The slack: input 100 ms newer than the last hook call is the same event.
        w = new World(0);
        bool any = false;
        for (int i = 0; i < 20; i++)
        {
            w.Key = w.Now + 800;
            w.Input = w.Key + HookWatch.SlackMs;
            if (w.Tick(1000) != HookWatch.None) any = true;
        }
        Assert(!any, "input " + HookWatch.SlackMs + " ms newer than the hook call gives no alarm");
        w = new World(0);
        w.Tick(1000);
        w.Key = 1800;
        w.Input = 1800 + HookWatch.SlackMs + 1;
        w.Tick(1000);
        Eq(w.Tick(1000), HookWatch.Unseen, "input " + (HookWatch.SlackMs + 1) + " ms newer is unseen");
    }

    static void Stalled()
    {
        var w = new World(0);
        w.Tick(1000);
        Eq(w.Tick(1250), HookWatch.None, "a tick 250 ms late is not a stall");
        Eq(w.Tick(1251), HookWatch.Stalled, "a tick 251 ms late is a stall");
        Eq(w.Tick(1000), HookWatch.None, "the tick after a stall is quiet");

        // The first tick has nothing to be late against.
        var fresh = new HookWatch();
        Eq(fresh.Tick(900000, 0, 0, 0), HookWatch.None, "the first tick of all is never a stall");

        // A stall is not held back by the wait after false alarms.
        w = new World(0);
        for (int i = 0; i < 12; i++) w.TickUnseen(1000);
        Assert(w.Watch.FalseAlarms >= 2, "false alarms were counted");
        int before = w.Alarms.Count;
        Assert(w.Now == 12000 && w.Alarms[w.Alarms.Count - 1] == 8000, "the wait after the third false alarm runs to 16 s");
        Eq(w.TickUnseen(2000), HookWatch.Stalled, "a stall during the wait is an alarm at once");
        Eq(w.Alarms.Count, before + 1, "and it puts the hooks in");
        Assert(w.Watch.FalseAlarms >= 2, "a stall that found the hooks in place does not change the wait");
    }

    static void BackOff()
    {
        // Input that no hook can see, for five minutes, with both hooks alive: a mouse
        // jiggler, a touch screen, typing in an Administrator window.
        var w = new World(0);
        for (int i = 0; i < 300; i++) w.TickUnseen(1000);
        var gaps = new List<int>();
        for (int i = 1; i < w.Alarms.Count; i++) gaps.Add(w.Alarms[i] - w.Alarms[i - 1]);
        Eq(w.Alarms[0], 2000, "the first alarm comes after two ticks");
        Assert(gaps.Count >= 8, "the alarms go on");
        string got = string.Join(",", gaps.GetRange(0, Math.Min(8, gaps.Count)).ConvertAll(g => g.ToString()).ToArray());
        Assert(got == "2000,4000,8000,16000,30000,30000,30000,30000", "the waits between false alarms: got " + got);
        Assert(w.Alarms.Count <= 14, "at most 14 reinstalls in five minutes of unseen input, got " + w.Alarms.Count);
        Assert(!w.Reasons.Contains(HookWatch.Stalled) && !w.Reasons.Contains(HookWatch.Refresh), "all of them for unseen input");

        // One key that a hook sees ends the wait.
        w.Now += 300; w.SeenKey(0); w.Now -= 300;
        w.Tick(1000);
        Eq(w.Watch.FalseAlarms, 0, "a hook call after the reinstall clears the count");
        int n = w.Alarms.Count;
        w.TickUnseen(1000);
        w.TickUnseen(1000);
        Eq(w.Alarms.Count, n + 1, "and the next unseen input is an alarm after two ticks again");

        // A reinstall that found an old hook gone was a real one: no wait after it.
        w = new World(0);
        w.OldHooksGone = true;
        for (int i = 0; i < 20; i++) w.TickUnseen(1000);
        Eq(w.Watch.FalseAlarms, 0, "a removed hook is not a false alarm");
        Eq(w.Alarms.Count, 10, "with hooks that die again and again, an alarm every two ticks");

        // During the wait the dead hook case is still found when the wait ends.
        w = new World(0);
        for (int i = 0; i < 40; i++) w.TickUnseen(1000);
        int last = w.Alarms[w.Alarms.Count - 1];
        Assert(w.Now - last < HookWatch.MaxWaitMs + 2 * HookWatch.TickMs, "no wait is longer than 30 s and two ticks");
    }

    static void Refresh()
    {
        var w = new World(0);
        // Typing all the time: the hooks get old and stay.
        for (int i = 0; i < 2400; i++) { w.Now += 500; w.SeenKey(0); w.Now -= 500; w.Tick(1000); }
        Eq(w.Alarms.Count, 0, "no refresh while the user types");
        // The user stops.
        for (int i = 0; i < 4; i++) w.Tick(1000);
        Eq(w.Alarms.Count, 0, "no refresh in the first 4.5 seconds of quiet");
        w.Tick(1000);
        Eq(w.Alarms.Count, 1, "a refresh once the input is 5 seconds old");
        Assert(w.Reasons.Count == 1 && w.Reasons[0] == HookWatch.Refresh, "and it is a refresh");
        for (int i = 0; i < 1799; i++) w.Tick(1000);
        Eq(w.Alarms.Count, 1, "the next one not before 30 minutes");
        w.Tick(1000);
        Eq(w.Alarms.Count, 2, "the next one at 30 minutes");
        Eq(w.Watch.FalseAlarms, 0, "a refresh is not a false alarm");

        w = new World(0);
        for (int i = 0; i < 1799; i++) w.Tick(1000);
        Eq(w.Alarms.Count, 0, "hooks younger than 30 minutes are not refreshed");
    }

    static void Wrap()
    {
        // The tick count wraps from int.MaxValue to int.MinValue after 24.9 days.
        var w = new World(int.MaxValue - 4500);
        bool any = false;
        for (int i = 0; i < 12; i++)
        {
            w.Now = unchecked(w.Now + 600); w.SeenKey(0); w.Now = unchecked(w.Now - 600);
            if (w.Tick(1000) != HookWatch.None) any = true;
        }
        Assert(w.Now < 0, "the clock went past the wrap");
        Assert(!any, "typing across the wrap gives no alarm");

        w = new World(int.MaxValue - 2500);
        w.Tick(1000);
        w.Tick(1000);
        w.UnseenInput(-600);     // just before the wrap
        Eq(w.Tick(1000), HookWatch.None, "unseen input before the wrap: first tick");
        Eq(w.Tick(1000), HookWatch.Unseen, "unseen input before the wrap: alarm after it");
        w = new World(int.MaxValue - 500);
        Eq(w.Tick(1000), HookWatch.None, "a tick on time across the wrap is not a stall");
        Eq(w.Tick(3000), HookWatch.Stalled, "a late tick after the wrap is a stall");
    }

    // Found by the audit of 2026-12-05.
    static void Audit()
    {
        Assert(HookWatch.Forget(HookWatch.Stalled, false, false), "a stall reinstall forgets the word, also when the input looks seen");
        Assert(HookWatch.Forget(HookWatch.Refresh, true, false), "an old hook that was gone forgets the word");
        Assert(HookWatch.Forget(HookWatch.Unseen, false, true), "unseen input forgets the word");
        Assert(!HookWatch.Forget(HookWatch.Refresh, false, false), "a refresh with the old hooks in place keeps the word");

        // One false alarm, then a PC left alone for 25 days. A refresh every 30 minutes puts
        // the hooks in, and no hook call after it clears the false alarm. The wait after the
        // false alarm must not come back when the tick count wraps.
        var w = new World(0);
        w.Tick(1000);
        w.TickUnseen(1000);
        Eq(w.TickUnseen(1000), HookWatch.Unseen, "the false alarm");
        for (int i = 0; i < 25 * 24 * 3600; i++) w.Tick(1000);
        Eq(w.Watch.FalseAlarms, 1, "25 idle days later the false alarm still counts");
        int found = -1;
        for (int s = 1; s <= 40 && found < 0; s++)
            if (w.TickUnseen(1000) == HookWatch.Unseen) found = s;
        Assert(found > 0 && found <= 32, "a dead hook after 25 idle days is found within 32 s, got " + found);
    }

    public static void Run(ref int p, ref int f)
    {
        Quiet();
        Unseen();
        Stalled();
        BackOff();
        Refresh();
        Wrap();
        Audit();
        Console.WriteLine("hook check: {0} checks", passed + failed);
        p += passed;
        f += failed;
    }
}
