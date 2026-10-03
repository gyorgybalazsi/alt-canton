//! The ledger explorer's page: one participant's store drawn as a graph, filtered from the left,
//! with the selected node's details and, on an active contract, its choices on the right.
//!
//! Built to wasm32 and served by `altcanton-explorer`; `cargo xtask build-explorer` builds it.

// Natively only the model's tests run, and the page itself is never called.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

mod api;
mod model;

use altcanton_explorer_api::{
    Arg, ArgValue, Catalog, ChoiceDesc, ControllersRequest, ControllersResponse, CreateRequest,
    ExerciseRequest, FieldDesc, FieldType, Graph, Info, NodeKind, SubmitResponse, TemplateDesc,
};
use dioxus::prelude::*;
use model::{ellipsize, STRUCTURAL, layout, short_party, visible, Filters, Model, Status, StatusFilter, NODE_H, NODE_W};
use std::collections::{BTreeMap, BTreeSet};

fn main() {
    #[cfg(target_arch = "wasm32")]
    dioxus::launch(App);
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("the explorer runs in a browser: build it with `cargo xtask build-explorer`");
}

/// The pan and zoom of the drawing: a point `p` of the layout is drawn at `p * k + (tx, ty)`.
#[derive(Clone, Copy, PartialEq, Debug)]
struct View { tx: f64, ty: f64, k: f64 }

/// The drawing area's place on the page, for zooming about the cursor.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
struct Area { x: f64, y: f64, w: f64, h: f64 }

const POLL_MS: u32 = 2500;

fn kind_color(k: NodeKind) -> &'static str {
    match k {
        NodeKind::Transaction => "var(--tx)",
        NodeKind::Created => "var(--created)",
        NodeKind::Exercised => "var(--exercised)",
        NodeKind::Fetched => "var(--fetched)",
        NodeKind::Reassignment => "var(--reassign)",
        NodeKind::Topology => "var(--topology)",
        NodeKind::Party => "var(--party)",
    }
}

fn edge_style(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "ACTION" | "CONSEQUENCE" => ("var(--e-tree)", ""),
        "CONSUMES" => ("var(--e-consumes)", ""),
        "TARGET" => ("var(--e-target)", "5 4"),
        "ASSIGNS" | "UNASSIGNS" => ("var(--reassign)", "6 3"),
        "HOSTS" | "KEYS" => ("var(--topology)", "2 3"),
        _ => ("var(--e-party)", "2 3"),
    }
}

/// The view that fits a `w` by `h` layout into `area`, never zoomed past 1.
fn fit(area: Area, w: f64, h: f64) -> View {
    if area.w <= 0.0 || w <= 0.0 {
        return View { tx: 20.0, ty: 10.0, k: 1.0 };
    }
    let k = ((area.w - 40.0) / w).min((area.h - 20.0) / h).clamp(0.15, 1.0);
    View { tx: 20.0, ty: 10.0, k }
}

#[component]
fn App() -> Element {
    let mut info = use_signal(|| None::<Info>);
    let mut catalog = use_signal(Catalog::default);
    let model = use_signal(Model::default);
    let mut error = use_signal(|| None::<String>);
    let filters = use_signal(Filters::default);
    let mut selected = use_signal(|| None::<String>);
    let mut view = use_signal(|| View { tx: 20.0, ty: 10.0, k: 1.0 });
    let mut area = use_signal(Area::default);
    let mut auto = use_signal(|| true);
    let mut loaded = use_signal(|| false);
    let reloads = use_signal(|| 0u64);

    // The first fetch of everything, then the graph again on every tick while auto-refresh is on.
    use_future(move || async move {
        match api::get::<Info>("/api/info").await {
            Ok(i) => info.set(Some(i)),
            Err(e) => error.set(Some(e)),
        }
        if let Ok(c) = api::get::<Catalog>("/api/catalog").await {
            catalog.set(c);
        }
        loop {
            load(model, error).await;
            if !*loaded.peek() {
                loaded.set(true);
            }
            api::sleep(POLL_MS).await;
            while !*auto.peek() {
                api::sleep(300).await;
            }
        }
    });
    // A manual reload, and the one an exercise asks for.
    use_effect(move || {
        if reloads() > 0 {
            spawn(async move { load(model, error).await });
        }
    });

    let measure = move || async move { area.set(canvas_area()); };

    let keep = use_memo(move || visible(&model.read(), &filters.read()));
    // The width columns wrap at, in layout units. Kept apart from `area` so that re-measuring an
    // unchanged canvas lays nothing out again.
    let mut wrap = use_signal(|| 1600.0);
    use_effect(move || {
        let w = (area().w * 1.35).max(1000.0).round();
        if w != *wrap.peek() {
            wrap.set(w);
        }
    });
    let lay = use_memo(move || layout(&model.read(), &keep.read(), wrap()));

    // Fit once the first graph arrives.
    use_effect(move || {
        if loaded() {
            spawn(async move {
                measure().await;
                // A new width can move the wrap, so let the layout catch up before reading it.
                api::sleep(0).await;
                let l = lay.peek();
                view.set(fit(*area.peek(), l.width, l.height));
            });
        }
    });

    // The parties this participant submits for on its own. An external party it hosts is left out:
    // the participant refuses to submit for one without its wallet's signature.
    let hosted = use_memo(move || match info.read().as_ref() {
        Some(i) => {
            let m = model.read();
            let external = m.external();
            m.hosted_by(&i.node).into_iter().filter(|p| !external.contains(p)).collect()
        }
        None => BTreeSet::new(),
    });

    // A new filter lays the graph out anew, so fit it again.
    use_effect(move || {
        let _ = filters.read();
        if *loaded.peek() {
            spawn(async move {
                measure().await;
                // A new width can move the wrap, so let the layout catch up before reading it.
                api::sleep(0).await;
                let l = lay.peek();
                view.set(fit(*area.peek(), l.width, l.height));
            });
        }
    });

    let mut drag = use_signal(|| None::<(f64, f64, View, bool)>);

    let v = view();
    let m = model.read();
    let keep_r = keep.read();
    let l = lay.read();
    // A selection a filter hides highlights nothing, though the details panel still shows it.
    let sel = selected().and_then(|id| m.by_id.get(&id).copied()).filter(|&i| keep_r[i]);
    let neighbours: BTreeSet<usize> = match sel {
        Some(s) => m.out[s].iter().map(|&e| m.by_id[&m.edge(e).to])
            .chain(m.inc[s].iter().map(|&e| m.by_id[&m.edge(e).from])).collect(),
        None => BTreeSet::new(),
    };
    let shown = keep_r.iter().filter(|k| **k).count();
    let node_label = info.read().as_ref().map(|i| i.node.clone()).unwrap_or_default();
    let participant = info.read().as_ref().map(|i| i.participant.clone()).unwrap_or_default();

    rsx! {
        div { class: "app",
            header { class: "top",
                span { class: "brand", "alt-canton ledger explorer" }
                span { class: "who", "participant " b { "{node_label}" } " · {participant}" }
                span { class: "spacer" }
                span { class: "count", "{shown} of {m.graph.nodes.len()} nodes" }
                label { class: "toggle",
                    input { r#type: "checkbox", checked: auto(), onchange: move |e| auto.set(e.checked()) }
                    "auto-refresh"
                }
                button { onclick: move |_| { let mut r = reloads; r += 1; }, "Refresh" }
                button { onclick: move |_| async move {
                        measure().await;
                        api::sleep(0).await;
                        let l = lay.peek();
                        view.set(fit(*area.peek(), l.width, l.height));
                    }, "Fit" }
            }
            if let Some(e) = error() {
                div { class: "error", "{e}" }
            }
            div { class: "body",
                Sidebar { model, filters, hosted }
                main { class: "canvas",
                    svg {
                        width: "100%",
                        height: "100%",
                        onmouseenter: move |_| async move { measure().await },
                        onwheel: move |e| {
                            e.prevent_default();
                            let d = e.delta().strip_units().y;
                            let factor = if d > 0.0 { 1.0 / 1.12 } else { 1.12 };
                            let a = *area.peek();
                            let p = e.client_coordinates();
                            let (cx, cy) = (p.x - a.x, p.y - a.y);
                            let v = *view.peek();
                            let k = (v.k * factor).clamp(0.1, 3.0);
                            let r = k / v.k;
                            view.set(View { tx: cx - (cx - v.tx) * r, ty: cy - (cy - v.ty) * r, k });
                        },
                        onmousedown: move |e| {
                            let p = e.client_coordinates();
                            drag.set(Some((p.x, p.y, *view.peek(), false)));
                        },
                        onmousemove: move |e| {
                            let d = *drag.peek();
                            if let Some((x0, y0, v0, _)) = d {
                                let p = e.client_coordinates();
                                let (dx, dy) = (p.x - x0, p.y - y0);
                                if dx.abs() + dy.abs() > 3.0 {
                                    drag.set(Some((x0, y0, v0, true)));
                                    view.set(View { tx: v0.tx + dx, ty: v0.ty + dy, k: v0.k });
                                }
                            }
                        },
                        onmouseup: move |_| {
                            // A click on the background, not a drag, clears the selection.
                            let d = *drag.peek();
                            if let Some((_, _, _, false)) = d {
                                selected.set(None);
                            }
                            drag.set(None);
                        },
                        onmouseleave: move |_| drag.set(None),
                        defs {
                            for (name, color) in [("tree", "var(--e-tree)"), ("consumes", "var(--e-consumes)"),
                                ("target", "var(--e-target)"), ("other", "var(--e-party)")]
                            {
                                marker { id: "arrow-{name}", view_box: "0 0 10 10", ref_x: "9", ref_y: "5",
                                    marker_width: "7", marker_height: "7", orient: "auto-start-reverse",
                                    path { d: "M 0 0 L 10 5 L 0 10 z", fill: "{color}" }
                                }
                            }
                        }
                        g { transform: "translate({v.tx} {v.ty}) scale({v.k})",
                            for (name, x, y) in l.bands.iter() {
                                text { key: "band-{name}", x: "{x}", y: "{y + 16.0}", class: "band", "{name}" }
                            }
                            for (e, edge) in m.graph.edges.iter().enumerate() {
                                {
                                    let (a, b) = (m.by_id[&edge.from], m.by_id[&edge.to]);
                                    match (l.pos[a], l.pos[b]) {
                                        (Some(pa), Some(pb)) => {
                                            let (color, dash) = edge_style(&edge.kind);
                                            let marker = match edge.kind.as_str() {
                                                "ACTION" | "CONSEQUENCE" => "tree",
                                                "CONSUMES" => "consumes",
                                                "TARGET" => "target",
                                                _ => "other",
                                            };
                                            let lit = sel.is_some_and(|s| s == a || s == b);
                                            let d = edge_path(&edge.kind, pa, pb);
                                            let class = if lit { "edge lit" } else if sel.is_some() { "edge dim" } else { "edge" };
                                            rsx! {
                                                path { key: "e{e}", class: "{class}", d: "{d}", stroke: "{color}",
                                                    stroke_dasharray: "{dash}", fill: "none",
                                                    marker_end: "url(#arrow-{marker})",
                                                    title { "{edge.kind}" }
                                                }
                                            }
                                        }
                                        _ => rsx! {},
                                    }
                                }
                            }
                            for (i, n) in m.graph.nodes.iter().enumerate() {
                                if let Some((x, y)) = l.pos[i] {
                                    {
                                        let f = &m.facts[i];
                                        let id = n.id.clone();
                                        let is_sel = sel == Some(i);
                                        let mut class = String::from("node");
                                        if is_sel { class.push_str(" selected"); }
                                        else if sel.is_some() && !neighbours.contains(&i) { class.push_str(" dim"); }
                                        match f.status {
                                            Some(Status::Archived) => class.push_str(" archived"),
                                            Some(Status::InTransit) => class.push_str(" transit"),
                                            _ => {}
                                        }
                                        let title = ellipsize(&f.title, 20);
                                        let sub = ellipsize(&f.subtitle, 24);
                                        rsx! {
                                            g { key: "{id}", class: "{class}", transform: "translate({x} {y})",
                                                onmousedown: move |e| e.stop_propagation(),
                                                onmouseup: move |e| e.stop_propagation(),
                                                onclick: move |e| { e.stop_propagation(); selected.set(Some(id.clone())); },
                                                rect { width: "{NODE_W}", height: "{NODE_H}", rx: "7",
                                                    fill: "var(--node-bg)", stroke: "{kind_color(n.kind)}" }
                                                rect { width: "5", height: "{NODE_H}", rx: "2", fill: "{kind_color(n.kind)}" }
                                                text { x: "12", y: "16", class: "t1", "{title}" }
                                                text { x: "12", y: "31", class: "t2", "{sub}" }
                                                title { "{n.kind.label()}: {f.title} {f.subtitle}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if shown == 0 && loaded() {
                        div { class: "empty", "Nothing matches these filters." }
                    }
                    Legend {}
                }
                Details { model, catalog, selected, hosted, reloads }
            }
        }
    }
}

/// The drawing area's place on the page, read from the DOM. **Read when it is needed**, because the
/// window can change size at any time and nothing here listens for it.
fn canvas_area() -> Area {
    #[cfg(target_arch = "wasm32")]
    {
        let r = web_sys::window().and_then(|w| w.document())
            .and_then(|d| d.query_selector(".canvas").ok().flatten())
            .map(|e| e.get_bounding_client_rect());
        if let Some(r) = r {
            return Area { x: r.x(), y: r.y(), w: r.width(), h: r.height() };
        }
    }
    Area::default()
}

/// Fetch the graph and replace the model, unless nothing changed.
async fn load(mut model: Signal<Model>, mut error: Signal<Option<String>>) {
    match api::get::<Graph>("/api/graph").await {
        Ok(g) => {
            if model.peek().graph != g {
                model.set(Model::new(g));
            }
            if error.peek().is_some() {
                error.set(None);
            }
        }
        Err(e) => error.set(Some(e)),
    }
}

/// A tree edge runs down the left of its column; any other edge curves between the nearer sides.
fn edge_path(kind: &str, (ax, ay): (f64, f64), (bx, by): (f64, f64)) -> String {
    if matches!(kind, "ACTION" | "CONSEQUENCE") && (bx - ax).abs() < NODE_W {
        let x = ax + 10.0;
        return format!("M {x} {} L {x} {} L {} {}", ay + NODE_H, by + NODE_H / 2.0, bx, by + NODE_H / 2.0);
    }
    let (sx, ex) = if bx >= ax + NODE_W { (ax + NODE_W, bx) } else if bx + NODE_W <= ax { (ax, bx + NODE_W) }
        else { (ax + NODE_W, bx + NODE_W) };
    let (sy, ey) = (ay + NODE_H / 2.0, by + NODE_H / 2.0);
    let bend = ((ex - sx).abs() / 2.0).max(40.0);
    let (c1, c2) = if ex >= sx { (sx + bend, ex - bend) } else if (bx - ax).abs() < NODE_W { (sx + bend, ex + bend) }
        else { (sx - bend, ex + bend) };
    format!("M {sx} {sy} C {c1} {sy}, {c2} {ey}, {ex} {ey}")
}

#[component]
fn Legend() -> Element {
    rsx! {
        div { class: "legend",
            for k in NodeKind::ALL {
                span { class: "chip", span { class: "dot", style: "background: {kind_color(k)}" } "{k.label()}" }
            }
            span { class: "chip", span { class: "line", style: "border-color: var(--e-consumes)" } "consumes" }
            span { class: "chip", span { class: "line dashed", style: "border-color: var(--e-target)" } "target" }
        }
    }
}

#[component]
fn Sidebar(model: Signal<Model>, filters: Signal<Filters>, hosted: Memo<BTreeSet<String>>) -> Element {
    let m = model.read();
    let f = filters.read().clone();
    let mut counts: BTreeMap<NodeKind, usize> = BTreeMap::new();
    for n in &m.graph.nodes {
        *counts.entry(n.kind).or_default() += 1;
    }
    let domains = m.domains();
    let parties = m.parties();
    let templates = m.templates();
    let hosted = hosted.read();
    rsx! {
        aside { class: "sidebar",
            h3 { "Node kinds" }
            for k in NodeKind::ALL {
                label { class: "row",
                    input { r#type: "checkbox", checked: f.kinds.contains(&k),
                        onchange: move |e| {
                            let mut w = filters.write();
                            if e.checked() { w.kinds.insert(k); } else { w.kinds.remove(&k); }
                        }
                    }
                    span { class: "dot", style: "background: {kind_color(k)}" }
                    "{k.label()}"
                    span { class: "n", "{counts.get(&k).copied().unwrap_or(0)}" }
                }
            }
            div { class: "row small",
                button { onclick: move |_| filters.write().kinds = NodeKind::ALL.into_iter().collect(), "all" }
                button { onclick: move |_| filters.write().kinds = [NodeKind::Transaction, NodeKind::Created,
                    NodeKind::Exercised, NodeKind::Fetched, NodeKind::Reassignment].into_iter().collect(), "events" }
                button { onclick: move |_| filters.write().kinds = [NodeKind::Topology, NodeKind::Party]
                    .into_iter().collect(), "topology" }
            }
            if domains.len() > 1 {
                h3 { "Domains" }
                for d in domains.iter().cloned() {
                    label { class: "row",
                        input { r#type: "checkbox", checked: f.domains.is_empty() || f.domains.contains(&d),
                            onchange: {
                                let d = d.clone();
                                let all = domains.clone();
                                move |e: FormEvent| {
                                    let mut w = filters.write();
                                    if w.domains.is_empty() { w.domains = all.clone(); }
                                    if e.checked() { w.domains.insert(d.clone()); } else { w.domains.remove(&d); }
                                    if w.domains == all { w.domains.clear(); }
                                }
                            }
                        }
                        "{d}"
                    }
                }
            }
            h3 { "Party" }
            select { onchange: move |e| { let v = e.value(); filters.write().party = (!v.is_empty()).then_some(v); },
                option { value: "", selected: f.party.is_none(), "any party" }
                for p in parties.iter() {
                    option { value: "{p}", selected: f.party.as_ref() == Some(p),
                        {party_option(p, &hosted)} }
                }
            }
            h3 { "Template" }
            select { onchange: move |e| { let v = e.value(); filters.write().template = (!v.is_empty()).then_some(v); },
                option { value: "", selected: f.template.is_none(), "any template" }
                for t in templates.iter() {
                    option { value: "{t}", selected: f.template.as_ref() == Some(t), "{t}" }
                }
            }
            h3 { "Contracts" }
            div { class: "seg",
                for (label, s) in [("all", StatusFilter::All), ("active", StatusFilter::Active), ("archived", StatusFilter::Archived)] {
                    button { class: if f.status == s { "on" } else { "" },
                        onclick: move |_| filters.write().status = s, "{label}" }
                }
            }
            h3 { "Search" }
            input { r#type: "search", placeholder: "contract id, choice, party…", value: "{f.search}",
                oninput: move |e| filters.write().search = e.value() }
            button { class: "reset", onclick: move |_| filters.set(Filters::default()), "Reset filters" }
        }
    }
}

#[component]
fn Details(model: Signal<Model>, catalog: Signal<Catalog>, selected: Signal<Option<String>>,
    hosted: Memo<BTreeSet<String>>, reloads: Signal<u64>) -> Element
{
    let m = model.read();
    let Some(i) = selected().and_then(|id| m.by_id.get(&id).copied()) else {
        return rsx! {
            aside { class: "details",
                p { class: "hint", "Click a node to see it. Drag to pan, scroll to zoom." }
                p { class: "hint", "An active contract lists the choices its template's catalog entry names, and exercises one through the participant." }
                Create { model, catalog, hosted, reloads }
            }
        };
    };
    let n = m.node(i).clone();
    let f = m.facts[i].clone();
    let payload = m.payload(i);
    let neighbours: Vec<(String, String, String, bool)> = m.out[i].iter().map(|&e| (e, true))
        .chain(m.inc[i].iter().map(|&e| (e, false)))
        .map(|(e, out)| {
            let edge = m.edge(e);
            let other = if out { &edge.to } else { &edge.from };
            let o = m.by_id[other];
            (edge.kind.clone(), other.clone(), format!("{} {}", m.facts[o].title, m.facts[o].subtitle), out)
        })
        .collect();
    let cid = n.str_prop("contract_id").map(str::to_string);
    let template = match (n.str_prop("template_module"), n.str_prop("template_name")) {
        (Some(module), Some(name)) => catalog.read().template(module, name).cloned()
            .map(|t| (module.to_string(), name.to_string(), Some(t)))
            .or(Some((module.to_string(), name.to_string(), None))),
        _ => None,
    };
    rsx! {
        aside { class: "details",
            div { class: "kind", style: "color: {kind_color(n.kind)}", "{n.kind.label()}" }
            h2 { "{f.title}" }
            if let Some(s) = f.status {
                span { class: "status {s.label().replace(' ', \"-\")}", "{s.label()}" }
            }
            if n.kind == NodeKind::Created {
                match (f.status, cid, template) {
                    // Rendered for an archived contract too, so the outcome of the exercise that
                    // archived it stays on screen after the graph refreshes.
                    (Some(s), Some(cid), Some((module, name, Some(t)))) => rsx! {
                        Exercise { key: "{cid}", contract_id: cid, module, template: name, choices: t.choices,
                            status: s, model, hosted, reloads }
                    },
                    (Some(Status::Active), _, Some((module, name, None))) => rsx! {
                        p { class: "hint", "The catalog names no choices for {module}:{name}." }
                    },
                    (Some(s), _, _) => rsx! { p { class: "hint", "This contract is {s.label()}, so no choice can be exercised on it." } },
                    _ => rsx! {},
                }
            }
            table { class: "props",
                if let Some(d) = &f.domain { tr { th { "domain" } td { "{d}" } } }
                if let Some(o) = f.offset { tr { th { "offset" } td { "{o}" } } }
                if let Some(t) = &f.template { tr { th { "template" } td { "{t}" } } }
                // A contract's payload has a table of its own below.
                for (k, v) in n.props.iter().filter(|(k, _)| !matches!(k.as_str(), "domain" | "offset"))
                    .filter(|(k, _)| n.kind != NodeKind::Created || STRUCTURAL.contains(&k.as_str()))
                {
                    tr { key: "{k}", th { "{k}" } td { class: "mono", "{v}" } }
                }
            }
            if n.kind == NodeKind::Created && !payload.is_empty() {
                h3 { "Payload" }
                table { class: "props",
                    for (k, v) in payload.iter() { tr { key: "{k}", th { "{k}" } td { class: "mono", "{v}" } } }
                }
            }
            h3 { "Edges" }
            ul { class: "edges",
                for (kind, other, label, out) in neighbours {
                    li { key: "{kind}-{other}-{out}",
                        span { class: "ek", if out { "→ {kind}" } else { "← {kind}" } }
                        a { href: "#", onclick: move |e| { e.prevent_default(); selected.set(Some(other.clone())); },
                            "{label}" }
                    }
                }
            }
        }
    }
}

/// A party as an option reads by name, and says when this participant hosts it.
fn party_option(p: &str, hosted: &BTreeSet<String>) -> String {
    if hosted.contains(p) { format!("{} (hosted here)", short_party(p)) } else { short_party(p).to_string() }
}

/// A raw input as the argument its field declares.
fn arg_value(ty: FieldType, raw: &str) -> Result<ArgValue, String> {
    let raw = raw.trim();
    match ty {
        FieldType::Int => raw.parse().map(ArgValue::Int).map_err(|_| format!("{raw:?} is not an integer")),
        FieldType::Timestamp => raw.parse().map(ArgValue::Timestamp)
            .map_err(|_| format!("{raw:?} is not a count of microseconds")),
        FieldType::Bool => match raw {
            "true" => Ok(ArgValue::Bool(true)),
            "false" | "" => Ok(ArgValue::Bool(false)),
            other => Err(format!("{other:?} is not true or false")),
        },
        FieldType::Text | FieldType::Party | FieldType::ContractId if raw.is_empty() => Err("empty".into()),
        FieldType::Text | FieldType::Party | FieldType::ContractId => Ok(ArgValue::Text(raw.to_string())),
    }
}

fn args_of(fields: &[FieldDesc], raw: &BTreeMap<String, String>) -> Result<Vec<Arg>, String> {
    fields.iter().map(|fd| {
        let v = raw.get(&fd.name).map(String::as_str).unwrap_or("");
        arg_value(fd.ty, v).map(|value| Arg { name: fd.name.clone(), value })
            .map_err(|e| format!("{}: {e}", fd.name))
    }).collect()
}

#[component]
fn Exercise(contract_id: String, module: String, template: String, choices: Vec<ChoiceDesc>,
    status: Status, model: Signal<Model>, hosted: Memo<BTreeSet<String>>, mut reloads: Signal<u64>) -> Element
{
    let mut choice = use_signal(|| None::<usize>);
    let mut raw = use_signal(BTreeMap::<String, String>::new);
    let mut act_as = use_signal(String::new);
    let mut controllers = use_signal(|| None::<Result<Vec<String>, String>>);
    let mut result = use_signal(|| None::<Result<SubmitResponse, String>>);
    let mut busy = use_signal(|| false);

    let cid = contract_id.clone();
    let choices_c = choices.clone();
    // Who controls the choice, asked again whenever the choice or its arguments change.
    use_effect(move || {
        let Some(c) = choice() else { return };
        let desc = choices_c[c].clone();
        let Ok(args) = args_of(&desc.fields, &raw()) else {
            controllers.set(None);
            return;
        };
        let req = ControllersRequest { contract_id: cid.clone(), choice: desc.name.clone(), args };
        spawn(async move {
            let answer = api::post::<_, ControllersResponse>("/api/controllers", &req).await.map(|r| r.parties);
            if let Ok(ps) = &answer {
                let hosted = hosted.peek();
                let current = act_as.peek().clone();
                if (current.is_empty() || !ps.contains(&current))
                    && let Some(p) = ps.iter().find(|p| hosted.contains(*p)).or(ps.first())
                {
                    act_as.set(p.clone());
                }
            }
            controllers.set(Some(answer));
        });
    });

    if status != Status::Active {
        return rsx! {
            p { class: "hint", "This contract is {status.label()}, so no choice can be exercised on it." }
            Outcome { result }
        };
    }
    if choices.is_empty() {
        return rsx! { p { class: "hint", "{module}:{template} has no choices in the catalog." } };
    }
    let m = model.read();
    let parties = party_choices(&m, &hosted.read());
    let contracts = m.active_contracts();
    let picked = choice().map(|c| choices[c].clone());
    let parsed = picked.as_ref().map(|c| args_of(&c.fields, &raw()));
    let can_submit = !busy() && !act_as().is_empty() && matches!(parsed, Some(Ok(_)));
    let hosted_r = hosted.read().clone();

    rsx! {
        div { class: "exercise",
            h3 { "Exercise a choice" }
            div { class: "choices",
                for (ci, c) in choices.iter().enumerate() {
                    button { key: "{c.name}", class: if choice() == Some(ci) { "on" } else { "" },
                        onclick: move |_| { choice.set(Some(ci)); raw.set(BTreeMap::new()); result.set(None); },
                        "{c.name}"
                        if c.consuming { span { class: "tag", "consuming" } }
                    }
                }
            }
            if let Some(c) = picked.clone() {
                Fields { fields: c.fields.clone(), raw, parties: parties.clone(), contracts: contracts.clone() }
                if let Some(Err(e)) = &parsed {
                    p { class: "hint", "{e}" }
                }
                match controllers() {
                    Some(Ok(ps)) => rsx! {
                        p { class: "hint", "Controlled by "
                            for p in ps.iter() { b { key: "{p}", title: "{p}", "{short_party(p)} " } }
                        }
                    },
                    Some(Err(e)) => rsx! { p { class: "hint", "Controllers unknown: {e}" } },
                    None => rsx! {},
                }
                label { class: "field",
                    span { "act as" }
                    select { onchange: move |e| act_as.set(e.value()),
                        option { value: "", selected: act_as().is_empty(), "choose a party" }
                        for p in parties.iter() {
                            option { value: "{p}", selected: act_as() == *p,
                                {party_option(p, &hosted_r)} }
                        }
                    }
                }
                button { class: "submit", disabled: !can_submit,
                    onclick: {
                        let (contract_id, module, template, c) = (contract_id.clone(), module.clone(), template.clone(), c.clone());
                        move |_| {
                            let Ok(args) = args_of(&c.fields, &raw.peek()) else { return };
                            let req = ExerciseRequest {
                                act_as: vec![act_as.peek().clone()],
                                contract_id: contract_id.clone(),
                                module: module.clone(),
                                template: template.clone(),
                                choice: c.name.clone(),
                                args,
                            };
                            busy.set(true);
                            result.set(None);
                            spawn(async move {
                                let r = api::post::<_, SubmitResponse>("/api/exercise", &req).await;
                                busy.set(false);
                                result.set(Some(r));
                                reloads += 1;
                            });
                        }
                    },
                    if busy() { "Submitting…" } else { "Exercise {c.name}" }
                }
            }
            Outcome { result }
        }
    }
}

/// One input per field, each kept as typed in `raw` until a submit parses it.
#[component]
fn Fields(fields: Vec<FieldDesc>, raw: Signal<BTreeMap<String, String>>, parties: Vec<String>,
    contracts: Vec<(String, String)>) -> Element
{
    rsx! {
        for fd in fields.into_iter() {
            label { key: "{fd.name}", class: "field",
                span { "{fd.name} " em { "{fd.ty:?}" } }
                match fd.ty {
                    FieldType::Party => rsx! {
                        select { onchange: { let name = fd.name.clone(); move |e: FormEvent| { raw.write().insert(name.clone(), e.value()); } },
                            option { value: "", "choose a party" }
                            for p in parties.iter() {
                                option { value: "{p}", selected: raw.read().get(&fd.name) == Some(p), "{short_party(p)} · {ellipsize(p, 30)}" }
                            }
                        }
                    },
                    FieldType::ContractId => rsx! {
                        select { onchange: { let name = fd.name.clone(); move |e: FormEvent| { raw.write().insert(name.clone(), e.value()); } },
                            option { value: "", "choose an active contract" }
                            for (k, t) in contracts.iter() {
                                option { value: "{k}", selected: raw.read().get(&fd.name) == Some(k), "{t} · {ellipsize(k, 18)}" }
                            }
                        }
                    },
                    FieldType::Bool => rsx! {
                        input { r#type: "checkbox", checked: raw.read().get(&fd.name).map(String::as_str) == Some("true"),
                            onchange: { let name = fd.name.clone(); move |e: FormEvent| { raw.write().insert(name.clone(), e.checked().to_string()); } } }
                    },
                    _ => rsx! {
                        input { r#type: "text", value: "{raw.read().get(&fd.name).cloned().unwrap_or_default()}",
                            oninput: { let name = fd.name.clone(); move |e: FormEvent| { raw.write().insert(name.clone(), e.value()); } } }
                    },
                }
            }
        }
    }
}

/// The parties to offer: this participant's own first, then every other the graph names.
fn party_choices(m: &Model, hosted: &BTreeSet<String>) -> Vec<String> {
    let mut parties: Vec<String> = hosted.iter().cloned().collect();
    for p in m.parties() {
        if !parties.contains(&p) { parties.push(p); }
    }
    parties
}

#[component]
fn Outcome(result: Signal<Option<Result<SubmitResponse, String>>>) -> Element {
    match result() {
        Some(Ok(r)) => rsx! {
            div { class: if r.outcome == "APPLIED" { "result ok" } else { "result bad" },
                b { "{r.outcome}" }
                " at sequence {r.sequence} on {r.domain}, verdict at {r.verdict_sequence}"
                if !r.reason.is_empty() { div { "{r.reason}" } }
            }
        },
        Some(Err(e)) => rsx! { div { class: "result bad", "{e}" } },
        None => rsx! {},
    }
}

/// Create a contract of any template the catalog names, as a party this participant hosts.
#[component]
fn Create(model: Signal<Model>, catalog: Signal<Catalog>, hosted: Memo<BTreeSet<String>>,
    mut reloads: Signal<u64>) -> Element
{
    let mut picked = use_signal(|| None::<usize>);
    let mut raw = use_signal(BTreeMap::<String, String>::new);
    let mut act_as = use_signal(String::new);
    let mut domain = use_signal(String::new);
    let mut result = use_signal(|| None::<Result<SubmitResponse, String>>);
    let mut busy = use_signal(|| false);

    let templates: Vec<TemplateDesc> = catalog.read().templates.clone();
    if templates.is_empty() {
        return rsx! {};
    }
    let m = model.read();
    let parties = party_choices(&m, &hosted.read());
    let hosted_r = hosted.read().clone();
    let domains: Vec<String> = m.domains().into_iter().collect();
    let contracts = m.active_contracts();
    let t = picked().map(|i| templates[i].clone());
    let parsed = t.as_ref().map(|t| args_of(&t.fields, &raw()));
    let can_submit = !busy() && !act_as().is_empty() && matches!(parsed, Some(Ok(_)));
    rsx! {
        div { class: "exercise",
            h3 { "Create a contract" }
            label { class: "field",
                span { "template" }
                select { onchange: move |e| { picked.set(e.value().parse().ok()); raw.set(BTreeMap::new()); result.set(None); },
                    option { value: "", selected: picked().is_none(), "choose a template" }
                    for (i, t) in templates.iter().enumerate() {
                        option { value: "{i}", selected: picked() == Some(i), "{t.module}:{t.name}" }
                    }
                }
            }
            if let Some(t) = t.clone() {
                Fields { key: "{t.module}:{t.name}", fields: t.fields.clone(), raw, parties: parties.clone(), contracts }
                if let Some(Err(e)) = &parsed {
                    p { class: "hint", "{e}" }
                }
                label { class: "field",
                    span { "act as" }
                    select { onchange: move |e| act_as.set(e.value()),
                        option { value: "", selected: act_as().is_empty(), "choose a party" }
                        for p in parties.iter() {
                            option { value: "{p}", selected: act_as() == *p, {party_option(p, &hosted_r)} }
                        }
                    }
                }
                if domains.len() > 1 {
                    label { class: "field",
                        span { "domain" }
                        select { onchange: move |e| domain.set(e.value()),
                            option { value: "", "the participant's only domain" }
                            for d in domains.iter() { option { value: "{d}", selected: domain() == *d, "{d}" } }
                        }
                    }
                }
                button { class: "submit", disabled: !can_submit,
                    onclick: move |_| {
                        let Ok(args) = args_of(&t.fields, &raw.peek()) else { return };
                        let d = domain.peek().clone();
                        let req = CreateRequest {
                            act_as: vec![act_as.peek().clone()],
                            module: t.module.clone(),
                            template: t.name.clone(),
                            args,
                            domain: (!d.is_empty()).then_some(d),
                        };
                        busy.set(true);
                        result.set(None);
                        spawn(async move {
                            let r = api::post::<_, SubmitResponse>("/api/create", &req).await;
                            busy.set(false);
                            result.set(Some(r));
                            reloads += 1;
                        });
                    },
                    if busy() { "Submitting…" } else { "Create {t.name}" }
                }
            }
            Outcome { result }
        }
    }
}
