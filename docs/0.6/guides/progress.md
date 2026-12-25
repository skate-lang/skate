# Progress: an event stream every process can reach

This page shows how far an import has got. It runs on Postgres, with no other service:

1. The browser opens an event stream.
2. `onOpen` puts the stream in the import's group, and sends the import's current progress.
3. Whichever process takes a batch works it, and sends the new figure to the group from inside the batch's own transaction. Postgres therefore delivers the figures in the order the batches reached them.

The tests, `src/index.test.sk8` beside the app, use a real Postgres and intercept its channels. The tests of `skate serve` also serve this app from two processes at once, with a page's stream open on each.

<!-- example: examples/progress/src/index.sk8 -->
```sk8
// An import worked in batches, by whichever process gets to each, and a
// page that shows how far it has got. The page opens an event stream;
// the server puts it in the import's group; and each batch, on whichever
// server worked it, sends the new figure to that group in every process
// through a `Broadcast` (`@skate.broadcast.sk8`). Its
// tables are `schema.sql`.
//
// `skate-test`'s Postgres test runs `index.test.sk8` on a throwaway
// database that `DATABASE_URL` names, and `skate-serve`'s
// `postgres_channels.rs` serves it, two processes at once.

import @skate.broadcast [Broadcast];
import @skate.channel [Channel, ChannelMessage];
import @skate.html [html, Page];
import @skate.http [
    Application,
    EventStream,
    EventStreamHandler,
    NotFound,
    Request,
    Response,
    Routes,
];
import @skate.http.status [Status];
import @skate.process [Environment, Timers];
import @skate.sql [sql, Database];
import @skate.timestamp [Duration, Timestamp];

export type Context = {
    db: Database,
    timers: Timers,
    // Told when batches are queued, so that every process looks for
    // them at once.
    batchQueued: Channel,
    // The streams watching each import, in groups named `import:{id}`,
    // joined to every other process's through a Postgres channel.
    watchers: Broadcast,
};

// How far an import has got: what the page shows, and what each
// stream is sent.
export type Progress = { done: integer, total: integer };

type Settings = { DATABASE_URL: string };

constant settings = Environment.decode(Settings, Environment.read()) ?? panic('set DATABASE_URL');

export constant db = Database.configure(settings.DATABASE_URL) ?? panic('a Postgres URL');

// The group of the streams watching one import.
constant watching = (importId: integer): string => `import:{importId}`;

constant readProgress = (context: Context, importId: integer): Result<Progress | null, Error> =>
    context.db.fetchOneOrNull(Progress, sql`SELECT done, total FROM imports WHERE id = {importId}`);

// A stream opens: into the import's group first, then where the import
// has got to. In that order no figure is lost: one reached after the
// read is sent to the group, and one before it is in what was read
// (a figure reached in between may come twice, or just before the one
// read, so the page keeps the larger).
constant watch = (
    stream: EventStream,
    importId: integer,
    context: Context,
): Result<integer, Error> => {
    context.watchers.add(stream, watching(importId));
    constant progress = try readProgress(context, importId) ?? return ok(importId);
    try stream.sendJson(Progress, progress);
    return ok(importId);
};

constant progressFeed = EventStreamHandler.create(onOpen = watch);

// `GET /imports/:id/progress`, opened by the page's `EventSource`: an
// ordinary request that returns. The server keeps the stream, and no
// worker waits on it.
constant handleProgress = (
    request: Request<{ id: integer }>,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    try readProgress(context, request.params.id) ??
        fail NotFound({ reason: `no import {request.params.id}` });
    return ok(response.setEventStream(request, progressFeed, context, request.params.id));
};

constant page = Page.create();

// `GET /imports/:id`: the bar, filled as far as the import has got, and
// the script that moves it. The browser reconnects by itself when a
// stream ends, and is sent the figure again.
constant handlePage = (
    request: Request<{ id: integer }>,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant importId = request.params.id;
    constant progress = try readProgress(context, importId) ??
        fail NotFound({ reason: `no import {importId}` });
    return ok(
        response.setHtml(
            page.finish({
                title: `Import {importId}`,
                body: html`<h1>Import {importId}</h1>
<progress id="bar" max="{progress.total}" value="{progress.done}" data-feed="/imports/{importId}/progress"></progress>
<script>
const bar = document.getElementById('bar');
new EventSource(bar.dataset.feed).onmessage = (event) => \{
    const progress = JSON.parse(event.data);
    bar.max = progress.total;
    bar.value = Math.max(bar.value, progress.done);
};
</script>`,
            }),
        ),
    );
};

type NewImport = { total: integer };

// `POST /imports`: an import of `total` rows, queued as batches of ten.
// Every process is told after the commit, so the batches are there when
// they look; if this process stops in between, the minute's sweep finds
// them.
constant handleImport = (
    request: Request,
    response: Response,
    context: Context,
): Result<Response, Error> => {
    constant wanted = try request.decodeJson(NewImport);
    try context.db.beginTransaction();
    defer context.db.rollback();
    constant created = try context.db.fetchOne(
        type { id: integer },
        sql`INSERT INTO imports (total) VALUES ({wanted.total}) RETURNING id`,
    );
    mutable left = wanted.total;
    while (left > 0) {
        constant size = (left < 10) ? left : 10;
        try context.db.execute(
            sql`INSERT INTO batches (import_id, size) VALUES ({created.id}, {size})`,
        );
        left -= size;
    }
    try context.db.commit();
    try context.batchQueued.publish('');
    return ok(response.setStatus(Status.created).setJson(type { id: integer }, created));
};

type Batch = { importId: integer, size: integer };

// Takes one queued batch, if there is one, and works it. `SKIP LOCKED`
// keeps two processes from taking the same one.
constant workOne = (context: Context): Result<boolean, Error> => {
    try context.db.beginTransaction();
    defer context.db.rollback();
    constant batch = try context.db.fetchOneOrNull(
        Batch,
        sql`DELETE FROM batches
            WHERE id = (SELECT id FROM batches ORDER BY id FOR UPDATE SKIP LOCKED LIMIT 1)
            RETURNING import_id AS "importId", size`,
    ) ?? return ok(false);
    // The batch's rows would be read and stored here: this one counts them.
    constant progress = try context.db.fetchOne(
        Progress,
        sql`UPDATE imports SET done = done + {batch.size} WHERE id = {batch.importId}
            RETURNING done, total`,
    );
    // Sent inside the transaction, on its connection: Postgres delivers
    // it at the commit, in the order the commits happened, so the figures
    // arrive in the order they were reached whichever process reached
    // them, and a batch that rolls back sends nothing.
    try context.watchers.sendJson(watching(batch.importId), Progress, progress);
    try context.db.commit();
    return ok(true);
};

// Works the queue, up to ten batches each time, when batches are queued,
// when news of them may have been lost, and every minute regardless.
export constant sweep = (context: Context): Result<void, Error> => {
    // Set first, so a failure below doesn't end the sweeping.
    context.timers.set('sweep-batches', Timestamp.now() + Duration.fromMinutes(1), context, sweep);
    mutable worked = 0;
    mutable more = true;
    while (more && worked < 10) {
        more = try workOne(context);
        worked += 1;
    }
    if (more) {
        context.timers.set('sweep-batches', Timestamp.now(), context, sweep);
    }
    return ok();
};

constant onBatchQueued = (message: ChannelMessage, context: Context): Result<void, Error> =>
    sweep(context);

constant onBatchesMissed = (channel: string, context: Context): Result<void, Error> =>
    sweep(context);

// Listens for batches, then works whatever was queued while nobody was
// listening. The `Broadcast` needs nothing here: it listens from the
// first stream that joins it.
constant start = (context: Context): Result<void, Error> => {
    context.batchQueued.subscribe(context, onBatchQueued, onBatchesMissed);
    return sweep(context);
};

constant pages = Routes.create(Context)
    .add('POST', '/imports', handleImport)
    .add('GET', '/imports/:id', handlePage)
    .add('GET', '/imports/:id/progress', handleProgress)
    .finish();

constant respond = (request: Request, response: Response, context: Context): Response =>
    pages.dispatch(request, response, context).catch((error) => ok(response.answer(error)));

export constant app = Application.create(
    context = Context({
        db,
        timers: Timers.create(),
        batchQueued: Channel.configure(db, 'batch_queued') ?? panic('a channel'),
        watchers: Broadcast.create(Channel.configure(db, 'import_progress') ?? panic('a channel')),
    }),
    onRequest = respond,
    onStart = start,
);
```
