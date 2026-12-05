// The password check, tried in every order of events.
//
// PasswordState holds what the hook knows about the focused field. It has no thread and no
// clock, so this file can drive it with a clock of its own and a model of the rest of the
// world: a field that is or is not a password field, focus moves that the hook sees (Tab,
// Enter, a click) or does not see (a page that moves the focus by itself), a program that moves
// its focus at once or some time after the key, and a worker whose answers are fast, slow,
// right, late or failed.
//
// A schedule is a short list of moves. The test runs every schedule up to a length, with every
// kind of worker, and holds each key against the rules below. The rules are the promises the
// README makes about password fields. A rule that breaks prints the shortest schedule that
// breaks it.
using System;
using System.Text;
using Vietype;

static class PasswordModelTests
{
    const int Wait = PasswordWatch.WaitMs, Settle = PasswordWatch.SettleMs, Fresh = PasswordWatch.FreshMs;

    static Prop held, back, announced, noOldAnswer, yesStays, intime, oneWait;

    // A move in a schedule.
    const int Key = 0;            // a letter key
    // 1..4: time passes
    static readonly int[] Pause = { 0, 10, 50, Settle, Fresh };
    const int SeenToPw = 5;       // the hook sees a focus move, and the program is in a password field at once
    const int SeenToPwLate = 6;   // the same, but the program moves its focus 100 ms later
    const int SeenToText = 7;     // the hook sees a focus move into a normal field
    const int UnseenToPw = 8;     // a page moves the focus into a password field by itself
    const int UnseenToText = 9;   // and out of it
    const int UnseenToPwSoon = 10; // and into one 20 ms from now, which can be while a question is out
    const int SeenToTextLate = 11;
    const int SeenToPwVeryLate = 12; // the program needs longer than SettleMs to move its focus
    const int Kinds = 13, QuickKinds = 11;
    static readonly string[] MoveNames =
    {
        "key", "10ms", "50ms", "250ms", "300ms", "seen->pw", "seen->pw+100ms", "seen->text",
        "unseen->pw", "unseen->text", "unseen->pw+20ms", "seen->text+100ms", "seen->pw+260ms"
    };

    // How the worker behaves: how long each question takes, which questions fail, and whether
    // the other program looks at its focus when the question arrives or just before it answers.
    sealed class Worker
    {
        public int[] Latency;
        public int[] Works;       // 1 the question gets an answer, 0 it fails
        public bool LooksAtEnd;
        public bool Fast, NeverFails;
        public int Longest;

        public Worker(int[] latency, int[] works, bool looksAtEnd)
        {
            Latency = latency;
            Works = works;
            LooksAtEnd = looksAtEnd;
            Fast = true;
            foreach (int l in latency) { if (l > Wait) Fast = false; if (l > Longest) Longest = l; }
            NeverFails = true;
            foreach (int w in works) if (w == 0) NeverFails = false;
        }

        public override string ToString()
        {
            var sb = new StringBuilder("answers take");
            foreach (int l in Latency) sb.Append(' ').Append(l);
            sb.Append(" ms, work");
            foreach (int w in Works) sb.Append(' ').Append(w);
            sb.Append(LooksAtEnd ? ", looks at the end" : ", looks at the start");
            return sb.ToString();
        }
    }

    sealed class Sim
    {
        readonly Worker worker;
        readonly PasswordState st = new PasswordState();
        long now;
        // The world.
        bool pw;                       // the focused field is a password field
        long pwSince;                  // when it last changed
        long lastSeenMove = long.MinValue / 4; // the last move the hook saw
        bool pwSinceSeenMove;          // the focus was in a password field at some time since then
        readonly long[] dueAt = new long[16];
        readonly bool[] dueTo = new bool[16];
        int due;                       // focus moves that the program has not made yet
        // The worker.
        bool busy, looked, works;
        int ask, gen, question, timeouts, doneAsk, doneAnswer;
        long startedAt, endsAt;
        // What the rules remember.
        bool yesHeld;
        long asker = -1;               // the first key late enough that it must ask again

        public Sim(Worker worker) { this.worker = worker; }

        void SetField(bool password)
        {
            if (password == pw) return;
            pw = password;
            pwSince = now;
            yesHeld = false;
            asker = -1;
            if (pw) pwSinceSeenMove = true;
        }

        void HookSeesMove()
        {
            st.FocusMoved(now);
            lastSeenMove = now;
            pwSinceSeenMove = pw;
            yesHeld = false;
            asker = -1;
        }

        void Start()
        {
            st.TakeQuestion(out ask, out gen);
            startedAt = now;
            endsAt = now + worker.Latency[question % worker.Latency.Length];
            works = worker.Works[question % worker.Works.Length] == 1;
            question++;
            looked = pw;
            busy = true;
            timeouts = 0;
        }

        void Finish()
        {
            bool saw = worker.LooksAtEnd ? pw : looked;
            int answer = works ? (saw ? 1 : 0) : -1;
            st.Answer(ask, gen, answer, startedAt, now);
            busy = false;
            doneAsk = ask;
            doneAnswer = answer;
            if (st.HasQuestion) Start();
        }

        long NextEvent()
        {
            long next = long.MaxValue;
            for (int i = 0; i < due; i++) if (dueAt[i] < next) next = dueAt[i];
            if (busy && endsAt < next) next = endsAt;
            return next;
        }

        // Runs everything that happens up to and at the given time.
        void Advance(long to)
        {
            while (true)
            {
                int which = -1;
                long next = long.MaxValue;
                for (int i = 0; i < due; i++) if (dueAt[i] < next) { next = dueAt[i]; which = i; }
                bool workerFirst = busy && endsAt < next;
                if (workerFirst) next = endsAt;
                if (next > to) break;
                now = next;
                if (workerFirst) Finish();
                else
                {
                    bool target = dueTo[which];
                    due--;
                    dueAt[which] = dueAt[due];
                    dueTo[which] = dueTo[due];
                    SetField(target);
                }
            }
            now = to;
        }

        public void Move(int m)
        {
            if (m >= 1 && m <= 4) { Advance(now + Pause[m]); return; }
            switch (m)
            {
                case Key: PressKey(); break;
                case SeenToPw: SetField(true); HookSeesMove(); break;
                case SeenToText: SetField(false); HookSeesMove(); break;
                case UnseenToPw: SetField(true); break;
                case UnseenToText: SetField(false); break;
                case UnseenToPwSoon: Later(20, true); break;
                case SeenToPwLate: HookSeesMove(); Later(100, true); break;
                case SeenToTextLate: HookSeesMove(); Later(100, false); break;
                case SeenToPwVeryLate: HookSeesMove(); Later(Settle + 10, true); break;
            }
        }

        void Later(int ms, bool target)
        {
            if (due == dueAt.Length) return;
            dueAt[due] = now + ms;
            dueTo[due] = target;
            due++;
        }

        // What PasswordWatch.IsPassword does, with the model's clock.
        void PressKey()
        {
            long t = now, since = pwSince;
            bool field = pw, hadYes = yesHeld;
            int want = st.KeyNeedsQuestion(now);
            bool asked = want != 0;
            if (asked)
            {
                if (!busy) Start();
                if (st.WaitsForAnswers)
                {
                    long until = t + Wait;
                    while (!st.Handled(want))
                    {
                        long next = NextEvent();
                        if (next > until) break;
                        Advance(next);
                    }
                    if (!st.Handled(want))
                    {
                        Advance(until);
                        st.WaitTimedOut();
                        timeouts++;
                        oneWait.Ok(timeouts <= 1);
                    }
                }
            }
            bool verdict = st.Verdict;
            bool failed = asked && st.Handled(want) && doneAsk >= want && doneAnswer == -1;
            bool steady = pw == field && pwSince == since; // the field did not change while the key waited

            // Rules for a program that answers within the time the hook waits.
            if (worker.Fast && steady)
            {
                if (field && t - since >= Fresh) held.Ok(verdict || failed);
                if (!field && t - since >= Fresh) back.Ok(!verdict || failed);
                if (field && since - lastSeenMove < Settle) announced.Ok(verdict || failed);
            }
            // Rules for every program.
            noOldAnswer.Ok(!verdict || pwSinceSeenMove);
            if (steady && field)
            {
                if (hadYes) yesStays.Ok(verdict);
                // A question that went out before the field became a password field, or in
                // the same millisecond, can still come back with a late no. So the rule
                // starts when no such question is out.
                if (verdict && !(busy && startedAt <= since)) yesHeld = true;
            }
            if (worker.NeverFails && steady)
            {
                long quiet = Math.Max(since, lastSeenMove);
                if (asker >= 0 && t >= asker + 2 * worker.Longest) intime.Ok(verdict == field);
                if (asker < 0 && t >= quiet + Fresh) asker = t;
            }
        }
    }

    static long[] badBefore;

    static void Snapshot()
    {
        for (int i = 0; i < Prop.All.Count; i++) badBefore[i] = Prop.All[i].Bad;
    }

    static void NoteNew(Worker w, int[] moves, int len)
    {
        for (int i = 0; i < Prop.All.Count; i++)
        {
            Prop p = Prop.All[i];
            if (p.Bad == badBefore[i] || p.First != null) continue;
            int[] small = Shrink(w, moves, len, p);
            var sb = new StringBuilder();
            for (int k = 0; k < small.Length; k++) sb.Append(k == 0 ? "" : ", ").Append(MoveNames[small[k]]);
            p.Note(sb + " (" + w + ")");
        }
    }

    // Takes moves out of a schedule for as long as it still breaks the rule. The counts of
    // the trial runs are thrown away.
    static int[] Shrink(Worker w, int[] moves, int len, Prop p)
    {
        var cases = new long[Prop.All.Count];
        var bad = new long[Prop.All.Count];
        for (int i = 0; i < cases.Length; i++) { cases[i] = Prop.All[i].Cases; bad[i] = Prop.All[i].Bad; }
        var list = new System.Collections.Generic.List<int>();
        for (int i = 0; i < len; i++) list.Add(moves[i]);
        for (int i = 0; i < list.Count; )
        {
            int taken = list[i];
            list.RemoveAt(i);
            long before = p.Bad;
            var sim = new Sim(w);
            foreach (int m in list) sim.Move(m);
            if (p.Bad > before) i = 0;
            else { list.Insert(i, taken); i++; }
        }
        for (int i = 0; i < cases.Length; i++) { Prop.All[i].Cases = cases[i]; Prop.All[i].Bad = bad[i]; }
        return list.ToArray();
    }

    public static void Run(ref int passed, ref int failed, bool deep)
    {
        held = new Prop("a field that has been a password field for 300 ms gets no composed key, unless the question of that key failed");
        back = new Prop("a field that has been a normal field for 300 ms gets composed keys, unless the question of that key failed");
        announced = new Prop("a password field reached by Tab, Enter or a click gets no composed key, when the program moved its focus within 250 ms");
        noOldAnswer = new Prop("a yes never comes from before the last focus move the hook saw");
        yesStays = new Prop("after one yes, every key in that password field is left alone, also when later questions are slow or fail");
        intime = new Prop("with a slow program, the answer is right two answer times after the first key that asks again");
        oneWait = new Prop("while one question is out, at most one key waits for it");
        badBefore = new long[Prop.All.Count];

        int[][] latencies = deep
            ? new[] { new[] { 5 }, new[] { Wait }, new[] { Wait + 1 }, new[] { 200 }, new[] { 5, 200 }, new[] { 200, 5 }, new[] { Wait + 1, 5, 5 }, new[] { 700 } }
            : new[] { new[] { 5 }, new[] { Wait }, new[] { Wait + 1 }, new[] { 200 }, new[] { 5, 200 }, new[] { 200, 5 } };
        int[][] works = deep
            ? new[] { new[] { 1 }, new[] { 0, 1 }, new[] { 1, 0 }, new[] { 1, 1, 0 }, new[] { 0 } }
            : new[] { new[] { 1 }, new[] { 0, 1 }, new[] { 1, 0 } };
        var workers = new System.Collections.Generic.List<Worker>();
        foreach (int[] l in latencies)
            foreach (int[] w in works)
                foreach (bool end in new[] { false, true })
                    workers.Add(new Worker(l, w, end));

        // Every schedule, the short ones first, so the first one that breaks a rule is the
        // shortest.
        int kinds = deep ? Kinds : QuickKinds, maxLen = deep ? 6 : 5;
        var moves = new int[maxLen];
        for (int len = 1; len <= maxLen; len++)
        {
            long count = 1;
            for (int i = 0; i < len; i++) count *= kinds;
            for (long v = 0; v < count; v++)
            {
                long x = v;
                bool hasKey = false;
                for (int i = 0; i < len; i++, x /= kinds) { moves[i] = (int)(x % kinds); if (moves[i] == Key) hasKey = true; }
                if (!hasKey) continue; // the rules are checked at keys
                foreach (Worker w in workers)
                {
                    Snapshot();
                    var sim = new Sim(w);
                    for (int i = 0; i < len; i++) sim.Move(moves[i]);
                    NoteNew(w, moves, len);
                }
            }
        }

        // Long schedules, picked at random from a fixed seed.
        var r = new Random(20261204);
        int longRuns = deep ? 2000000 : 60000;
        var longMoves = new int[60];
        for (int n = 0; n < longRuns; n++)
        {
            int len = 8 + r.Next(52);
            for (int i = 0; i < len; i++) longMoves[i] = r.Next(3) == 0 ? Key : r.Next(Kinds);
            Worker w = workers[r.Next(workers.Count)];
            Snapshot();
            var sim = new Sim(w);
            for (int i = 0; i < len; i++) sim.Move(longMoves[i]);
            NoteNew(w, longMoves, len);
        }
        Prop.Report("password check", ref passed, ref failed);
    }
}
