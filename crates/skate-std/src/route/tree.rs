//! A route table's index: a tree of the patterns' segments, so finding
//! the route for a path costs in proportion to the path's segments, not
//! to the number of routes.
//!
//! A node has its literal children in a hash, then a child for each kind
//! of parameter, then the routes with a wildcard or a repeat from here
//! on (its tail). A pattern with optional parts is entered once for each
//! shape its paths can take (`/posts{/:slug}?` is `/posts` and
//! `/posts/:slug`). Finding a route walks the path's raw segments,
//! trying the literal first, then the parameters, then the tail, and
//! backs up when a branch dead-ends or its route's values don't fit:
//! `/files/abc` reaches `/files/*` after `/files/:id` turns it down for
//! an `integer`. The walk visits only nodes that the path's segments
//! lead to, so a path that no route's first segment matches is turned
//! away without trying any.
//!
//! Precedence needs no ordering at a node beyond that: the table refuses
//! two routes for one method that a path could match with neither more
//! specific, so the first route the walk finds that takes the path is
//! the most specific one. Routes on one node are kept most specific
//! first. Three kinds of table are the exception, where the first found
//! may not be the most specific: one with a pattern whose shapes a path
//! can take twice (`/docs{/v1}?/*`), one with a pattern the tree can't
//! hold (a repeated group, or too many optional parts), and one whose
//! `GET` and `HEAD` routes conflict, which the table doesn't refuse. The
//! tree then ranks every route that takes the path, as a scan would.
//!
//! Whether a route takes a path is the caller's to say: its regular
//! expression matches the raw path, and its values fit their types.

use std::collections::HashMap;
use std::rc::Rc;

use regex::Regex;
use skate_route::{Pattern, Relation, Segment};

/// Whether the route at a place takes a path, given its raw segments:
/// what taking it gave, or `None`.
pub(crate) type Takes<'a, T, E> = dyn FnMut(usize, &[&str]) -> Result<Option<T>, E> + 'a;

/// A route as the tree knows it.
pub(crate) struct Route {
    pub method: String,
    pub compiled: Rc<(Pattern, Regex)>,
}

/// What a path finds.
pub(crate) enum Found<T> {
    /// The route, by its place in the table, and what taking the path
    /// gave.
    Route(usize, T),
    /// No route for the method takes the path. The methods that have a
    /// route that does, in the table's order (`MethodNotAllowed`), or
    /// none (`NotFound`).
    Allowed(Vec<String>),
}

#[derive(Default)]
struct Node {
    literals: HashMap<String, Node>,
    /// By the parameter's kind ([`Segment::Param`]).
    params: Vec<(Option<String>, Node)>,
    /// Routes whose shape ends here, most specific first.
    ends: Vec<usize>,
    /// Routes whose shape has a wildcard or a repeat from here, most
    /// specific first. Their regular expressions match the rest.
    tail: Vec<usize>,
}

pub(crate) struct Tree {
    routes: Vec<Route>,
    root: Node,
    /// Routes the tree can't hold, tried for every path.
    unplaced: Vec<usize>,
    /// Whether the first route found may not be the most specific, so
    /// every route that takes the path is ranked.
    ranked: bool,
}

/// Whether a route added for `route` answers a request with `asked`: a
/// `GET` route answers `HEAD` too (RFC 9110), and the server sends
/// `HEAD` its headers without the body.
pub(crate) fn answers(route: &str, asked: &str) -> bool {
    route == asked || (route == "GET" && asked == "HEAD")
}

/// Whether one request could be answered by either: the routes whose
/// order on a node matters.
fn related(a: &str, b: &str) -> bool {
    a == b || matches!((a, b), ("GET", "HEAD") | ("HEAD", "GET"))
}

impl Tree {
    pub(crate) fn new(routes: Vec<Route>) -> Tree {
        let mut tree = Tree {
            routes,
            root: Node::default(),
            unplaced: Vec::new(),
            ranked: false,
        };
        for i in 0..tree.routes.len() {
            let Some(shapes) = tree.routes[i].compiled.0.shapes() else {
                tree.unplaced.push(i);
                tree.ranked = true;
                continue;
            };
            tree.ranked |= skate_route::shapes_overlap(&shapes);
            for shape in &shapes {
                let mut node = &mut tree.root;
                let mut tail = false;
                for segment in shape {
                    node = match segment {
                        Segment::Literal(text) => node.literals.entry(text.clone()).or_default(),
                        Segment::Param(kind) => {
                            let at = match node.params.iter().position(|(k, _)| k == kind) {
                                Some(at) => at,
                                None => {
                                    node.params.push((kind.clone(), Node::default()));
                                    node.params.len() - 1
                                }
                            };
                            &mut node.params[at].1
                        }
                        Segment::Rest => {
                            tail = true;
                            break;
                        }
                    };
                }
                let list = if tail { &mut node.tail } else { &mut node.ends };
                place(&tree.routes, list, i);
            }
        }
        // `GET` and `HEAD` routes both answer `HEAD`, and the table
        // checks conflicts within one method only.
        for (i, head) in tree.routes.iter().enumerate() {
            if head.method != "HEAD" {
                continue;
            }
            tree.ranked |= tree.routes.iter().enumerate().any(|(j, get)| {
                i != j
                    && get.method == "GET"
                    && head.compiled.0.relation(&get.compiled.0) == Relation::Conflict
            });
        }
        tree
    }

    /// The route at `i` in the table.
    pub(crate) fn route(&self, i: usize) -> &Route {
        &self.routes[i]
    }

    /// The route for `asked` that takes `raw_path`, most specific first,
    /// or the methods that have one. `takes` says whether a route takes
    /// the path, given the path's raw segments, and is asked once at
    /// most for each route.
    pub(crate) fn find<T, E>(
        &self,
        raw_path: &str,
        asked: &str,
        takes: &mut Takes<'_, T, E>,
    ) -> Result<Found<T>, E> {
        // Every pattern starts with `/`, so a path without one has no
        // route.
        let Some(rest) = raw_path.strip_prefix('/') else {
            return Ok(Found::Allowed(Vec::new()));
        };
        let segments: Vec<&str> = rest.split('/').collect();
        let takes = &mut |i: usize| takes(i, &segments);
        let answering = |i: usize| answers(&self.routes[i].method, asked);
        if !self.ranked {
            if let Some((i, taken)) = self.first(&self.root, &segments, &answering, takes)? {
                return Ok(Found::Route(i, taken));
            }
        } else {
            // As a scan would: every route that takes the path, in the
            // table's order, then the most specific first.
            let mut taking = Vec::new();
            for i in self.reachable(&segments) {
                if answering(i)
                    && let Some(taken) = takes(i)?
                {
                    taking.push((i, taken));
                }
            }
            taking.sort_by(|(a, _), (b, _)| {
                match self.routes[*a]
                    .compiled
                    .0
                    .relation(&self.routes[*b].compiled.0)
                {
                    Relation::MoreSpecific => std::cmp::Ordering::Less,
                    Relation::LessSpecific => std::cmp::Ordering::Greater,
                    _ => std::cmp::Ordering::Equal,
                }
            });
            if let Some((i, taken)) = taking.into_iter().next() {
                return Ok(Found::Route(i, taken));
            }
        }
        // Nothing for the method: which methods have a route that takes
        // the path. Every route answering it was tried above.
        let mut allowed: Vec<String> = Vec::new();
        for i in self.reachable(&segments) {
            if answering(i) || takes(i)?.is_none() {
                continue;
            }
            let method = self.routes[i].method.as_str();
            for name in [method, "HEAD"] {
                let added = name == method || method == "GET";
                if added && !allowed.iter().any(|a| a == name) {
                    allowed.push(name.to_string());
                }
            }
        }
        Ok(Found::Allowed(allowed))
    }

    /// The first route below `node` that answers and takes the path,
    /// whose segments from here are `segments`.
    fn first<T, E>(
        &self,
        node: &Node,
        segments: &[&str],
        answering: &dyn Fn(usize) -> bool,
        takes: &mut dyn FnMut(usize) -> Result<Option<T>, E>,
    ) -> Result<Option<(usize, T)>, E> {
        let Some((segment, after)) = segments.split_first() else {
            return try_each(&node.ends, answering, takes);
        };
        if let Some(child) = node.literals.get(*segment)
            && let Some(found) = self.first(child, after, answering, takes)?
        {
            return Ok(Some(found));
        }
        for (kind, child) in &node.params {
            // A plain parameter is one segment or more characters.
            if (kind.is_some() || !segment.is_empty())
                && let Some(found) = self.first(child, after, answering, takes)?
            {
                return Ok(Some(found));
            }
        }
        try_each(&node.tail, answering, takes)
    }

    /// Every route the path's segments lead to, whatever its method,
    /// each once, in the table's order.
    fn reachable(&self, segments: &[&str]) -> Vec<usize> {
        let mut found = self.unplaced.clone();
        collect(&self.root, segments, &mut found);
        found.sort_unstable();
        found.dedup();
        found
    }
}

/// The first of `routes` that answers and takes the path.
fn try_each<T, E>(
    routes: &[usize],
    answering: &dyn Fn(usize) -> bool,
    takes: &mut dyn FnMut(usize) -> Result<Option<T>, E>,
) -> Result<Option<(usize, T)>, E> {
    for &i in routes {
        if answering(i)
            && let Some(taken) = takes(i)?
        {
            return Ok(Some((i, taken)));
        }
    }
    Ok(None)
}

fn collect(node: &Node, segments: &[&str], found: &mut Vec<usize>) {
    let Some((segment, after)) = segments.split_first() else {
        found.extend(&node.ends);
        return;
    };
    if let Some(child) = node.literals.get(*segment) {
        collect(child, after, found);
    }
    for (kind, child) in &node.params {
        if kind.is_some() || !segment.is_empty() {
            collect(child, after, found);
        }
    }
    found.extend(&node.tail);
}

/// Puts route `i` in a node's list, before the first route it is more
/// specific than among those answering the same requests.
fn place(routes: &[Route], list: &mut Vec<usize>, i: usize) {
    let new = &routes[i];
    let at = list.iter().position(|&j| {
        related(&new.method, &routes[j].method)
            && new.compiled.0.relation(&routes[j].compiled.0) == Relation::MoreSpecific
    });
    match at {
        Some(at) => list.insert(at, i),
        None => list.push(i),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(method: &str, source: &str) -> Route {
        let pattern = skate_route::parse(source).unwrap_or_else(|e| panic!("{source}: {e:?}"));
        let regex = Regex::new(&pattern.regex()).expect("a regex");
        Route {
            method: method.to_string(),
            compiled: Rc::new((pattern, regex)),
        }
    }

    fn tree(routes: &[(&str, &str)]) -> Tree {
        Tree::new(routes.iter().map(|(m, s)| route(m, s)).collect())
    }

    /// What `GET path` (or `method`) finds, with every route asked: the
    /// pattern, or the allowed methods; and the patterns asked, in
    /// order. A route takes a path its regex matches, unless `refuses`
    /// says otherwise (a value that doesn't fit its type).
    fn find(
        tree: &Tree,
        method: &str,
        path: &str,
        refuses: &dyn Fn(&str, &str) -> bool,
    ) -> (String, Vec<String>) {
        let mut asked = Vec::new();
        let found = tree
            .find::<(), ()>(path, method, &mut |i, _| {
                let (pattern, regex) = &*tree.routes[i].compiled;
                asked.push(pattern.source.clone());
                Ok((regex.is_match(path) && !refuses(&pattern.source, path)).then_some(()))
            })
            .unwrap();
        let shown = match found {
            Found::Route(i, ()) => tree.routes[i].compiled.0.source.clone(),
            Found::Allowed(methods) => format!("allowed [{}]", methods.join(", ")),
        };
        (shown, asked)
    }

    fn fits(_: &str, _: &str) -> bool {
        false
    }

    /// `:id` is an integer: a segment that isn't digits doesn't fit.
    fn integer_ids(pattern: &str, path: &str) -> bool {
        pattern.contains(":id")
            && !path
                .rsplit('/')
                .next()
                .unwrap()
                .bytes()
                .all(|b| b.is_ascii_digit())
    }

    /// A table as large as the benchmark's: two routes under each of
    /// 500 first segments.
    fn large() -> Tree {
        let sources: Vec<String> = (0..500)
            .flat_map(|i| {
                [
                    format!("/section{i}/items"),
                    format!("/section{i}/items/:id"),
                ]
            })
            .collect();
        Tree::new(sources.iter().map(|s| route("GET", s)).collect())
    }

    #[test]
    fn a_miss_on_the_first_segment_asks_no_route() {
        let (found, asked) = find(&large(), "GET", "/nothing/here", &fits);
        assert_eq!(found, "allowed []");
        assert_eq!(asked, Vec::<String>::new());
    }

    #[test]
    fn a_hit_asks_only_the_route_it_takes() {
        let (found, asked) = find(&large(), "GET", "/section499/items/42", &fits);
        assert_eq!(found, "/section499/items/:id");
        assert_eq!(asked, ["/section499/items/:id"]);
        // A miss below a first segment that matched asks only the routes
        // under it that the path leads to.
        let (found, asked) = find(&large(), "GET", "/section7/items/42/more", &fits);
        assert_eq!(found, "allowed []");
        assert_eq!(asked, Vec::<String>::new());
    }

    #[test]
    fn a_value_that_doesnt_fit_falls_through_to_a_tail_at_the_same_depth() {
        let tree = tree(&[("GET", "/files/*"), ("GET", "/files/:id")]);
        let (found, asked) = find(&tree, "GET", "/files/abc", &integer_ids);
        assert_eq!(found, "/files/*");
        assert_eq!(asked, ["/files/:id", "/files/*"]);
        let (found, asked) = find(&tree, "GET", "/files/42", &integer_ids);
        assert_eq!(found, "/files/:id");
        assert_eq!(asked, ["/files/:id"]);
    }

    #[test]
    fn a_value_that_doesnt_fit_backs_up_a_level() {
        let tree = tree(&[
            ("GET", "/shop/*"),
            ("GET", "/shop/:category/:id"),
            ("GET", "/a/:slug/:word"),
            ("GET", "/a/new/:id"),
        ]);
        // Under `/shop/books`, `:id` doesn't fit; the tail one level up
        // takes it.
        let (found, asked) = find(&tree, "GET", "/shop/books/abc", &integer_ids);
        assert_eq!(found, "/shop/*");
        assert_eq!(asked, ["/shop/:category/:id", "/shop/*"]);
        // Under the literal `new`, `:id` doesn't fit; the parameter
        // beside the literal takes it.
        let (found, asked) = find(&tree, "GET", "/a/new/xyz", &integer_ids);
        assert_eq!(found, "/a/:slug/:word");
        assert_eq!(asked, ["/a/new/:id", "/a/:slug/:word"]);
        let (found, _) = find(&tree, "GET", "/a/new/7", &integer_ids);
        assert_eq!(found, "/a/new/:id");
    }

    #[test]
    fn the_order_of_add_doesnt_matter() {
        for routes in [
            [("GET", "/entries/:id"), ("GET", "/entries/new")],
            [("GET", "/entries/new"), ("GET", "/entries/:id")],
        ] {
            let tree = tree(&routes);
            assert_eq!(find(&tree, "GET", "/entries/new", &fits).0, "/entries/new");
            assert_eq!(find(&tree, "GET", "/entries/old", &fits).0, "/entries/:id");
        }
        // One node holding two routes for one method, ordered by
        // specificity: `/posts/:slug` is more specific than the optional
        // one, whichever came first.
        for routes in [
            [("GET", "/posts{/:slug}?"), ("GET", "/posts/:slug")],
            [("GET", "/posts/:slug"), ("GET", "/posts{/:slug}?")],
        ] {
            let tree = tree(&routes);
            assert_eq!(find(&tree, "GET", "/posts/hi", &fits).0, "/posts/:slug");
            assert_eq!(find(&tree, "GET", "/posts", &fits).0, "/posts{/:slug}?");
        }
    }

    #[test]
    fn optional_parts_and_trailing_slashes_are_as_the_pattern_says() {
        let tree = tree(&[("GET", "/feed{/}?"), ("GET", "/plain"), ("GET", "/")]);
        assert_eq!(find(&tree, "GET", "/feed", &fits).0, "/feed{/}?");
        assert_eq!(find(&tree, "GET", "/feed/", &fits).0, "/feed{/}?");
        assert_eq!(find(&tree, "GET", "/plain", &fits).0, "/plain");
        assert_eq!(find(&tree, "GET", "/plain/", &fits).0, "allowed []");
        assert_eq!(find(&tree, "GET", "/", &fits).0, "/");
        assert_eq!(find(&tree, "GET", "", &fits).0, "allowed []");
    }

    #[test]
    fn other_methods_are_allowed_in_the_tables_order() {
        let tree = tree(&[
            ("POST", "/entries/:id"),
            ("GET", "/entries/new"),
            ("GET", "/entries/:id"),
            ("DELETE", "/entries/:id/likes"),
        ]);
        assert_eq!(
            find(&tree, "PUT", "/entries/new", &fits).0,
            "allowed [POST, GET, HEAD]"
        );
        // A route whose value doesn't fit isn't one of them.
        assert_eq!(
            find(&tree, "PUT", "/entries/x", &|p, _| p == "/entries/:id").0,
            "allowed []"
        );
        // `GET` answers `HEAD`, and the most specific `GET` route does.
        assert_eq!(find(&tree, "HEAD", "/entries/new", &fits).0, "/entries/new");
        // A `POST` to `/entries/new` is the parameter's: the literal is
        // for `GET` only.
        assert_eq!(find(&tree, "POST", "/entries/new", &fits).0, "/entries/:id");
    }

    #[test]
    fn shapes_one_path_can_take_twice_are_ranked_as_routes() {
        // `/docs/:version/*` is more specific than `/docs{/v1}?/*`,
        // though for `/docs/v1/intro` the other's `/docs/v1/*` shape is:
        // the route, not the shape, decides.
        let tree = tree(&[("GET", "/docs{/v1}?/*"), ("GET", "/docs/:version/*")]);
        assert!(tree.ranked);
        assert_eq!(
            find(&tree, "GET", "/docs/v1/intro", &fits).0,
            "/docs/:version/*"
        );
        assert_eq!(find(&tree, "GET", "/docs/intro", &fits).0, "/docs{/v1}?/*");
    }

    #[test]
    fn a_pattern_the_tree_cant_hold_is_tried_for_every_path() {
        let tree = tree(&[("GET", "/a{/b}+"), ("GET", "/c")]);
        assert!(tree.ranked);
        assert_eq!(find(&tree, "GET", "/a/b/b", &fits).0, "/a{/b}+");
        assert_eq!(find(&tree, "GET", "/c", &fits).0, "/c");
    }

    #[test]
    fn conflicting_get_and_head_routes_go_by_the_tables_order() {
        // Both answer `HEAD /x/5` with neither more specific; the table
        // doesn't refuse them, since they're for two methods.
        let tree = tree(&[
            ("POST", "/x/:id(\\d+)"),
            ("HEAD", "/x/:slug"),
            ("GET", "/x/:id(\\d+)"),
        ]);
        assert!(tree.ranked);
        assert_eq!(find(&tree, "HEAD", "/x/5", &fits).0, "/x/:slug");
        assert_eq!(find(&tree, "GET", "/x/5", &fits).0, "/x/:id(\\d+)");
    }
}
