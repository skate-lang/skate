# Reminders: timers with a table as the truth

- **A timer set from a request is memory, and a row is the truth.** A restart forgets every timer, and a reload drops the old version's, so a timer a request set for one reminder would be lost with them. Two rules make it come back: **write the row first, then touch the timer**, so a process that dies between the two still has the row; and **keep one timer that sweeps the table, set in `onStart`, rather than one timer per row**. After a restart, `onStart` sweeps and finds every row still to do; after a reload the new version's does, and a request still running on the old version that adds a row afterwards is caught by the new version's next sweep. A request that adds a row due now sets the sweep's key to now, so it's prompt. A program built this way logs, at a release, only the sweep's own key, which its new version has set again; one that set a timer per reminder sees each one named. The worked example, `examples/reminders` (its `index.test.sk8` moves a test's clock with `advanceTime` to test the sweep):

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
