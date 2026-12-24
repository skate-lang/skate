//! Channels (decisions: *WebSockets and pub/sub*, 22 to 25 and 35),
//! where a run stops: `subscribe` and `publish` with no server and no
//! `interceptChannels`, one channel over `subscriptions.maximum`, a
//! context holding something of the run's, `loseMessages` on a channel
//! the test never subscribed to. What runs is `corpus/features/channels`;
//! a real server's channels on a real Redis are `skate-serve`'s
//! `channels.rs`.

use skate_semantics::Project;
use skate_vm::Limits;

/// A project whose `skate.toml` adds `config` and whose `src/index.sk8`
/// is `index`.
fn project(config: &str, index: &str) -> (tempfile::TempDir, Project) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("skate.toml"),
        format!(
            "[project]\nskate = '{}'\n\n[network]\ndestinations = ['redis://127.0.0.1:1']\n\n{config}",
            skate_config::read_current_minor()
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("src/index.sk8"), index).unwrap();
    let project = Project::from_config(&dir.path().join("skate.toml")).unwrap();
    (dir, project)
}

/// `main`'s result, or what stopped it, under the development profile as
/// `skate test` runs, on a thread of its own: a test's channels are its
/// thread's.
fn run(config: &str, index: &str) -> Result<String, String> {
    let (config, index) = (config.to_string(), index.to_string());
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let (_dir, project) = project(&config, &index);
            let loaded = skate_program::load(&project).map_err(|e| e.to_string())?;
            let main = loaded.entry_function("main").expect("a `main`");
            let mut run = loaded.run(Limits::default().enable_checks());
            let value = run
                .call(main, Vec::new())
                .map_err(|trap| trap.to_string())?;
            Ok(run.render(&value))
        })
        .unwrap()
        .join()
        .unwrap()
}

/// What every program here starts with: a channel, and functions to
/// subscribe it with.
const COMMON: &str = "import @skate.channel [Channel, ChannelMessage];
import @skate.redis [Redis];
import @skate.test [interceptChannels, loseMessages];

constant cache = Redis.configure('redis://127.0.0.1:1') ?? panic('configured');

type Nothing = { unused: boolean };

constant heard = (message: ChannelMessage, context: Nothing): Result<void, Error> => ok();

constant missed = (channel: string, context: Nothing): Result<void, Error> => ok();

constant named = (name: string): Channel => Channel.configure(cache, name) ?? panic('configured');
";

/// Without `interceptChannels`, a test has no server to subscribe at or
/// publish to, and both panic saying what to call; nothing is sent to
/// Redis, whose port here has nothing listening anyway (decisions:
/// *WebSockets and pub/sub*, 35).
#[test]
fn without_intercepting_subscribe_and_publish_panic_saying_what_to_call() {
    let subscribing = format!(
        "{COMMON}\nexport constant main = (): string => {{\n    named('orders').subscribe(Nothing({{ unused: false }}), heard, missed);\n    return 'subscribed';\n}};\n"
    );
    assert_eq!(
        run("", &subscribing).unwrap_err(),
        "`subscribe` needs a server to reach, and outside `skate serve` there's none: in a test, call `interceptChannels()` from `@skate.test` first, and a `publish` then runs this test's subscribers at once, with nothing sent to the server\n    at main (src/index.sk8:16:21)"
    );
    let publishing = format!(
        "{COMMON}\nexport constant main = (): string => {{\n    named('orders').publish('1') ?? panic('published');\n    return 'published';\n}};\n"
    );
    assert_eq!(
        run("", &publishing).unwrap_err(),
        "`publish` needs a server to reach, and outside `skate serve` there's none: in a test, call `interceptChannels()` from `@skate.test` first, and a `publish` then runs this test's subscribers at once, with nothing sent to the server\n    at main (src/index.sk8:16:21)"
    );
}

/// With `subscriptions.maximum = 2`, two channels may be subscribed:
/// subscribing to one again adds none and an unsubscribed one leaves
/// room, so the fourth channel is the one over, and the panic names the
/// setting where it's written (decisions: *WebSockets and pub/sub*, 22).
#[test]
fn one_channel_over_the_maximum_panics_naming_the_setting() {
    let index = format!(
        "{COMMON}
constant subscribe = (name: string): void => named(name).subscribe(Nothing({{ unused: false }}), heard, missed);

export constant main = (): string => {{
    interceptChannels();
    subscribe('a');
    subscribe('b');
    subscribe('a');
    named('b').unsubscribe();
    subscribe('c');
    subscribe('d');
    return 'all subscribed';
}};
"
    );
    assert_eq!(
        run(
            "[profiles.development.subscriptions]\nmaximum = 2\n",
            &index
        )
        .unwrap_err(),
        "this process can't subscribe to `d`: it already holds as many channels as `subscriptions.maximum` allows (2). Unsubscribe from channels you no longer need, or subscribe to one channel and put what varies in the message, or raise it under `[profiles.development.subscriptions]` in `skate.toml`\n    at subscribe (src/index.sk8:15:58)\n    at main (src/index.sk8:24:5)"
    );
    // One more room, and the same channels are all subscribed.
    assert_eq!(
        run(
            "[profiles.development.subscriptions]\nmaximum = 3\n",
            &index
        ),
        Ok("'all subscribed'".to_string())
    );
}

/// A `Lock` the run holds is given back as the run ends, before any
/// message can arrive, so a context holding one is a panic naming where
/// in the context it is, with what to do instead.
#[test]
fn a_context_holding_a_held_lock_panics_naming_the_field() {
    let index = "import @skate.channel [Channel, ChannelMessage];
import @skate.lock [Lock];
import @skate.redis [Redis];
import @skate.test [interceptChannels];
import @skate.timestamp [Duration];

constant cache = Redis.configure('redis://127.0.0.1:1') ?? panic('configured');

type Held = { guard: Lock };

constant heard = (message: ChannelMessage, context: Held): Result<void, Error> => ok();

constant missed = (channel: string, context: Held): Result<void, Error> => ok();

export constant main = (): string => {
    interceptChannels();
    constant lock = Lock.acquire('prices', Duration.fromSeconds(1)) ?? panic('free');
    constant prices = Channel.configure(cache, 'prices') ?? panic('configured');
    prices.subscribe(Held({ guard: lock }), heard, missed);
    return 'subscribed';
};
";
    assert_eq!(
        run("", index).unwrap_err(),
        "the subscription to `prices` can't be given `context.guard`, a `Lock` this run holds: take the lock in the handler instead, since this run gives it back as it ends, before any message arrives\n    at main (src/index.sk8:19:12)"
    );
}

/// `loseMessages` on a channel the test never subscribed to has no
/// `onMissed` to run, and says so rather than passing quietly.
#[test]
fn losing_messages_on_a_channel_never_subscribed_to_panics() {
    let index = format!(
        "{COMMON}\nexport constant main = (): string => {{\n    interceptChannels();\n    loseMessages(named('orders'));\n    return 'lost';\n}};\n"
    );
    assert_eq!(
        run("", &index).unwrap_err(),
        "`loseMessages` was given the channel `orders`, which this test hasn't subscribed to: call `interceptChannels()`, then subscribe to it (as the app's `onStart` does) before losing its messages\n    at main (src/index.sk8:17:5)"
    );
}
