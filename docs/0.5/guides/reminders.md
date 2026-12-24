# Reminders: timers backed by a table

**A timer set from a request is only in memory. The row in the table is the record that lasts.** A restart loses every timer, and a reload drops the old version's timers. If a request set one timer for each reminder, those reminders would be lost too. Two rules prevent this:

- **Write the row first, then set the timer.** If the process dies between the two, the row is still there.
- **Keep one timer that sweeps the table, and set it in `onStart`.** Don't set one timer per row. A sweep reads the whole table for rows that are due.

The sweep then finds every row in each case:

- After a restart, `onStart` sweeps and finds every row that is still to do.
- After a reload, the new version's `onStart` does the same. A request that is still running on the old version may add a row afterwards, and the new version's next sweep finds it.
- When a request adds a row that is due now, it sets the sweep's key to now, so the reminder isn't late.

At a release, a program built this way logs only the sweep's own key, which the new version has set again. A program that sets a timer per reminder logs the name of each one.

The worked example is `examples/reminders`. Its `index.test.sk8` moves a test's clock with `advanceTime` to test the sweep:

<!-- example: examples/reminders/src/index.sk8 -->
```sk8
// Reminders: `POST /reminders` with a JSON `message` and when it's `due`
// (`2026-11-20T09:00:00Z`) adds one, and each is sent once it's due. A
// row is the truth and the timer is memory: the request writes the row
// first, and one timer sweeps the table, set by `onStart`, so a restart
// or a reload finds every reminder still to send.

import @skate.http [Application, Request, Response, Routes];
import @skate.http.status [Status];
import @skate.log [log, Log];
import @skate.process [Timers];
import @skate.sql [sql, Database];
import @skate.timestamp [Duration, Timestamp];

constant db = try Database.configure('sqlite:reminders.sqlite');

export type Context = { db: Database, log: Log };

type Reminder = { id: integer, message: string };
type NewReminder = { message: string, due: Timestamp };

constant timers = Timers.create();

// Sends what's due, then looks again in a minute. It sets its next look
// first, so a failure below doesn't end the sweeping.
constant sweep = (context: Context): Result<void, Error> => {
    timers.set('sweep', Timestamp.now() + Duration.fromMinutes(1), context, sweep);
    constant due = try context.db.fetchAll(
        Reminder,
        sql`SELECT id, message FROM reminders WHERE sent IS NULL AND due <= {Timestamp.now()}`,
    );
    for (constant reminder in due) {
        context.log('info', `reminder: {reminder.message}`);
        try context.db.execute(
            sql`UPDATE reminders SET sent = {Timestamp.now()} WHERE id = {reminder.id}`,
        );
    }
    return ok();
};

// Before the first request: the table, then the first sweep, which
// sends what fell due while no version was running.
constant prepare = (context: Context): Result<void, Error> => {
    try context.db.execute(
        sql`CREATE TABLE IF NOT EXISTS reminders (
            id INTEGER PRIMARY KEY,
            message TEXT NOT NULL,
            due TEXT NOT NULL,
            sent TEXT
        )`,
    );
    return sweep(context);
};

// `POST /reminders`: the row first, then the sweep's key set to now, so
// one due already goes at once rather than at the next look.
constant handleAdd = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant reminder = try request.decodeJson(NewReminder);
    try context.db.execute(
        sql`INSERT INTO reminders (message, due) VALUES ({reminder.message}, {reminder.due})`,
    );
    timers.set('sweep', Timestamp.now(), context, sweep);
    return ok(response.setStatus(Status.created).setText('added\n'));
};

constant pages = Routes.create(Context).add('POST', '/reminders', handleAdd).finish();

constant respond = (request: Request, response: Response, context: Context): Response =>
    pages.dispatch(request, response, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    onRequest = respond,
    context = Context({ db, log }),
    onStart = prepare,
);
```
