# A back office on Postgres: flags and a job queue

This back office runs on Postgres, and several server processes serve it. It has two parts:

- **Feature flags.** Each process keeps the flags in memory. It reads them again whenever the trigger in [*On Postgres*](../std/channel.md#postgres) says that the table changed.
- **A queue of jobs.** A process runs a job as soon as the job is queued. A sweep (a read of the whole table) every minute finds any job whose message was lost.

The two parts need different kinds of work. A subscription handler does what every process must do for itself, but a job must be done only once. So every process is told about a job, and the table's `SKIP LOCKED` decides which process works it.

The tests, `src/index.test.sk8` beside the app, use a real Postgres and intercept its channels. The tests of `skate serve` also serve this app from two processes at once.

<!-- example: examples/backoffice/src/index.sk8 -->
```sk8
// A back office on Postgres, with no other service to run: feature
// flags every process keeps in memory, read again whenever a trigger
// says the table changed, and a queue of jobs, each run as soon as it's
// queued, with a sweep every minute for any whose news was lost
// (`@skate.channel.sk8`). Its tables are `schema.sql`.
//
// `skate-test`'s Postgres test runs `index.test.sk8` on a throwaway
// database that `DATABASE_URL` names, and `skate-serve`'s
// `postgres_channels.rs` serves it, two processes at once.

import @skate.channel [Channel, ChannelMessage];
import @skate.http [Application, Request, Response];
import @skate.http.status [Status];
import @skate.log [log];
import @skate.process [Environment, Shared, Timers];
import @skate.sql [sql, Database];
import @skate.timestamp [Duration, Timestamp];

export type Flags = { newCheckout: boolean, banner: string | null };

export type Context = {
    db: Database,
    // The flags as this process last read them: every request and call in the
    // process reads them without a query.
    flags: Shared<Flags>,
    timers: Timers,
    // Two Postgres channels: a trigger publishes on the first, a request
    // that queues a job on the second.
    flagsChanged: Channel,
    jobQueued: Channel,
};

type Settings = { DATABASE_URL: string };

constant settings = Environment.decode(Settings, Environment.read()) ?? panic('set DATABASE_URL');

export constant db = Database.configure(settings.DATABASE_URL) ?? panic('a Postgres URL');

// A context on `db`, its flags not read yet. Naming a channel does no
// I/O.
export constant contextOn = (database: Database): Context => Context({
    db: database,
    flags: Shared.create(Flags({ newCheckout: false, banner: null })),
    timers: Timers.create(),
    flagsChanged: Channel.configure(database, 'flags_changed') ?? panic('a channel'),
    jobQueued: Channel.configure(database, 'job_queued') ?? panic('a channel'),
});

// Reads the flags into this process's copy.
constant loadFlags = (context: Context): Result<void, Error> => {
    constant read = try context.db.fetchOne(
        Flags,
        sql`SELECT new_checkout AS "newCheckout", banner FROM flags`,
    );
    context.flags.set(read);
    return ok();
};

type Job = { id: integer, kind: string, orderId: integer };

constant perform = (context: Context, job: Job): Result<void, Error> => {
    log('info', `worked job {job.id}: {job.kind} for order {job.orderId}`);
    return ok();
};

// Takes one queued job, if there is one, and does it. `SKIP LOCKED`
// keeps two processes from taking the same one, so every process can be
// told about every job.
constant workOne = (context: Context): Result<boolean, Error> => {
    try context.db.beginTransaction();
    defer context.db.rollback();
    constant job = try context.db.fetchOneOrNull(
        Job,
        sql`DELETE FROM jobs
            WHERE id = (SELECT id FROM jobs ORDER BY id FOR UPDATE SKIP LOCKED LIMIT 1)
            RETURNING id, kind, order_id AS "orderId"`,
    ) ?? return ok(false);
    try perform(context, job);
    try context.db.commit();
    return ok(true);
};

// Works the queue, up to ten jobs each time. It runs when a job is queued,
// when news of one may have been lost, and every minute regardless: a
// notification reaches whoever is listening at most once, so the table
// is the truth, and this timer is what makes sure it's read.
export constant sweep = (context: Context): Result<void, Error> => {
    // Set first, so a failure below doesn't end the sweeping.
    context.timers.set('sweep-jobs', Timestamp.now() + Duration.fromMinutes(1), context, sweep);
    mutable done = 0;
    mutable more = true;
    while (more && done < 10) {
        more = try workOne(context);
        done += 1;
    }
    if (more) {
        context.timers.set('sweep-jobs', Timestamp.now(), context, sweep);
    }
    return ok();
};

// On every notification, and whenever one may have been missed (the
// connection dropped; this process fell behind), read the flags again,
// or run the queued jobs.
constant onFlagsChanged = (message: ChannelMessage, context: Context): Result<void, Error> =>
    loadFlags(context);

constant onFlagsMissed = (channel: string, context: Context): Result<void, Error> =>
    loadFlags(context);

constant onJobQueued = (message: ChannelMessage, context: Context): Result<void, Error> =>
    sweep(context);

constant onJobsMissed = (channel: string, context: Context): Result<void, Error> => sweep(context);

// Subscribes first, then reads: a change made in between is a message
// waiting for `onStart` to return, never one missed.
constant start = (context: Context): Result<void, Error> => {
    context.flagsChanged.subscribe(context, onFlagsChanged, onFlagsMissed);
    context.jobQueued.subscribe(context, onJobQueued, onJobsMissed);
    try loadFlags(context);
    // Whatever was queued while nobody was listening.
    return sweep(context);
};

type NewOrder = { item: string };

// Reads the flags from memory, and queues a job by a row and a
// notification in one transaction: Postgres sends the notification when
// the transaction commits, and not at all if it rolls back.
constant placeOrder = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant order = try request.decodeJson(NewOrder);
    constant checkout = (context.flags.get().newCheckout) ? 'new' : 'classic';
    try context.db.beginTransaction();
    defer context.db.rollback();
    constant placed = try context.db.fetchOne(
        type { id: integer },
        sql`INSERT INTO orders (item, checkout) VALUES ({order.item}, {checkout}) RETURNING id`,
    );
    try context.db.execute(sql`INSERT INTO jobs (kind, order_id) VALUES ('receipt', {placed.id})`);
    try context.jobQueued.publish('');
    try context.db.commit();
    return ok(response.setStatus(Status.created).setJson(type { id: integer }, placed));
};

constant respond = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    if (request.url.path == '/orders') {
        return placeOrder(request, response, context);
    }
    return ok(response.setJson(Flags, context.flags.get()));
};

export constant app = Application.create(
    context = contextOn(db),
    onRequest = (request: Request, response: Response, context: Context) =>
        respond(request, response, context) ?? panic('the request failed'),
    onStart = start,
);
```
