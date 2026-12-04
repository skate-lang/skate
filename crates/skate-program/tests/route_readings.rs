//! A route whose segments are literals and whole-segment parameters of
//! `string` and `integer` has its values read straight from the path's
//! segments when a matcher finds it; any other route by its regex and
//! the decoder, as `route.match` reads every route. The two must agree:
//! this reads routes from `corpus/vm/ok/route_readings` both ways, from
//! paths built of every kind of text a segment can hold, and holds them
//! to the same values. How a router picks a route is
//! `corpus/features/routes`.

use skate_semantics::Project;
use skate_vm::{Limits, Value};

/// Texts for a parameter's segment: integers in and out of their one
/// spelling and range, escapes good and broken, an escaped integer,
/// text beyond ASCII and an empty segment.
const TEXTS: &[&str] = &[
    "42",
    "0",
    "-7",
    "042",
    "+42",
    "-0",
    "4.0",
    "1e3",
    "9223372036854775807",
    "9223372036854775808",
    "-9223372036854775808",
    "abc",
    "a%2Fb",
    "caf%C3%A9",
    "%34%32",
    "%FF",
    "%2",
    "%",
    "a+b",
    "%20",
    "",
];

#[test]
fn routes_read_straight_from_the_path_read_what_their_regex_does() {
    let case =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/vm/ok/route_readings");
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let project = Project::load_case(&case).unwrap();
            let loaded = skate_program::load_with(
                &project,
                skate_std::natives(),
                Limits::default().enable_checks(),
                &Default::default(),
                skate_program::Tests::LeaveOut,
            )
            .unwrap();
            let mut run = loaded.run(Limits::default().enable_checks());
            let mut route = |name: &str| -> Value {
                let function = loaded.entry_function(name).expect("an entry");
                run.call(function, Vec::new()).expect("a route")
            };
            // Each route read directly, and a path for it with `{}` where
            // each parameter goes.
            let direct = [
                (route("entry"), "/entries/{}", 1),
                (route("name"), "/users/{}", 1),
                (route("issue"), "/orgs/{}/repos/{}/issues/{}", 3),
                (route("between"), "/a/{}/b", 1),
                (route("fixed"), "/static/page", 0),
                (route("trailing"), "/feed/{}/", 1),
                // Its literal is matched as a browser sends it.
                (route("accented"), "/caf%C3%A9/{}", 1),
            ];
            let matched = [
                (route("constrained"), "/n/{}", 1),
                (route("optional"), "/p/{}/{}", 2),
                (route("repeated"), "/t/{}/{}", 2),
                (route("beside"), "/v/v-{}", 1),
                (route("defaulted"), "/d/{}", 1),
            ];
            let vm = run.vm_mut();
            let mut taken = 0;
            let mut refused = 0;
            for (route, shape, parameters) in &direct {
                for path in fill(shape, *parameters) {
                    let (directly, by_regex) =
                        skate_std::read_both_ways(vm, route, &path).expect("read");
                    let Some(directly) = directly else {
                        panic!("{shape} isn't read directly");
                    };
                    // As Skate writes them: a record's type, each field's
                    // name and value, a string quoted.
                    let shown = |value: &Option<Value>| value.as_ref().map(|v| vm.render(v));
                    assert_eq!(shown(&directly), shown(&by_regex), "{path}");
                    match by_regex {
                        Some(_) => taken += 1,
                        None => refused += 1,
                    }
                }
            }
            // Both outcomes were compared, many times each.
            assert!(
                taken > 90 && refused > 40,
                "{taken} taken, {refused} refused"
            );
            for (route, shape, parameters) in &matched {
                let path = fill(shape, *parameters).next().expect("a path");
                let (directly, _) = skate_std::read_both_ways(vm, route, &path).expect("read");
                assert!(directly.is_none(), "{shape} is read directly");
            }
        })
        .expect("a thread")
        .join()
        .expect("the readings agreed");
}

/// Every path `shape` makes with each of its `parameters` filled from
/// [`TEXTS`], each parameter in turn taking every text while the others
/// take `42`, and for one parameter, every text.
fn fill(shape: &str, parameters: usize) -> impl Iterator<Item = String> {
    let shape = shape.to_string();
    let mut paths = Vec::new();
    if parameters == 0 {
        paths.push(shape.clone());
    }
    for parameter in 0..parameters {
        for text in TEXTS {
            let mut path = String::new();
            let mut at = 0;
            for (i, piece) in shape.split("{}").enumerate() {
                if i > 0 {
                    path.push_str(if at == parameter { text } else { "42" });
                    at += 1;
                }
                path.push_str(piece);
            }
            paths.push(path);
        }
    }
    paths.into_iter()
}
