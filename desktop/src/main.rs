//! `altcanton-desktop`: a window onto one participant. It reads the participant's own Neo4j store
//! and submits through the participant's submission service, the two things a participant
//! exposes. It holds no ledger state of its own and writes nothing to the store.
//!
//! ```sh
//! cd desktop && cargo run -- --store-uri neo4j://127.0.0.1:7787 --submission http://127.0.0.1:PORT
//! ```
//!
//! Every flag has a field in the window too, so it can start with none. `--user` and
//! `--password` default to the demo's `neo4j`/`password`.

mod args;
mod ledger;

use altcanton_view::browse::{ContractState, ContractSummary, RootAction};
use args::{format_fields, format_scalar};
use iced::widget::{
    button, checkbox, column, container, pick_list, row, rule, scrollable, space, text,
    text_editor, text_input,
};
use iced::widget::text::Wrapping;
use iced::{Element, Fill, Font, Length, Subscription, Task, Theme};
use ledger::{CommandSpec, Snapshot, Store};
use std::time::Duration;

fn main() -> iced::Result {
    iced::application(App::boot, App::update, App::view)
        .title(App::title)
        .subscription(App::subscription)
        .theme(App::theme)
        .window_size((1280.0, 800.0))
        .run()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab { Contracts, Transactions, Topology }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind { Exercise, Create, Reassign }

#[derive(Debug, Clone)]
enum Message {
    StoreUri(String),
    User(String),
    Password(String),
    Submission(String),
    Connect,
    Connected(Result<Store, String>),
    Refresh,
    Loaded(Result<Snapshot, String>),
    AutoRefresh(bool),
    Tab(Tab),
    ShowArchived(bool),
    Filter(String),
    Select(String),
    ActAs(String),
    Kind(Kind),
    Choice(String),
    Module(String),
    Template(String),
    Target(String),
    Args(text_editor::Action),
    CopyPayload,
    Submit,
    Submitted(Result<String, String>),
}

struct App {
    store_uri: String,
    user: String,
    password: String,
    submission: String,
    store: Option<Store>,
    connecting: bool,
    /// The last connection or read error, cleared by the next good read.
    error: Option<String>,
    snapshot: Snapshot,
    loading: bool,
    auto_refresh: bool,
    tab: Tab,
    show_archived: bool,
    filter: String,
    selected: Option<String>,
    act_as: Option<String>,
    kind: Kind,
    choice: String,
    module: String,
    template: String,
    target_domain: Option<String>,
    args: text_editor::Content,
    submitting: bool,
    result: Option<Result<String, String>>,
}

/// `--flag value` pairs, falling back to an environment variable and then to a default.
fn flag(argv: &[String], name: &str, env: &str, default: &str) -> String {
    argv.windows(2).find(|w| w[0] == name).map(|w| w[1].clone())
        .or_else(|| std::env::var(env).ok())
        .unwrap_or_else(|| default.to_string())
}

impl App {
    fn boot() -> (App, Task<Message>) {
        let argv: Vec<String> = std::env::args().collect();
        let app = App {
            store_uri: flag(&argv, "--store-uri", "STORE_URI", "neo4j://127.0.0.1:7787"),
            user: flag(&argv, "--user", "STORE_USER", "neo4j"),
            password: flag(&argv, "--password", "STORE_PASSWORD", "password"),
            submission: flag(&argv, "--submission", "SUBMISSION_URI", ""),
            store: None,
            connecting: false,
            error: None,
            snapshot: Snapshot::default(),
            loading: false,
            auto_refresh: true,
            tab: Tab::Contracts,
            show_archived: false,
            filter: String::new(),
            selected: None,
            act_as: None,
            kind: Kind::Exercise,
            choice: String::new(),
            module: String::new(),
            template: String::new(),
            target_domain: None,
            args: text_editor::Content::new(),
            submitting: false,
            result: None,
        };
        // A store named on the command line is connected at once.
        let connect = argv.iter().any(|a| a == "--store-uri");
        (app, if connect { Task::done(Message::Connect) } else { Task::none() })
    }

    fn title(&self) -> String {
        match &self.store {
            Some(_) => format!("alt-canton · {}", self.store_uri),
            None => "alt-canton".into(),
        }
    }

    fn theme(&self) -> Theme { Theme::Dark }

    fn subscription(&self) -> Subscription<Message> {
        if self.store.is_some() && self.auto_refresh {
            iced::time::every(Duration::from_secs(2)).map(|_| Message::Refresh)
        } else {
            Subscription::none()
        }
    }

    fn load(&mut self) -> Task<Message> {
        match (&self.store, self.loading) {
            (Some(store), false) => {
                self.loading = true;
                Task::perform(ledger::load(store.clone()), Message::Loaded)
            }
            // One read at a time: a slow store would otherwise queue a read per tick.
            _ => Task::none(),
        }
    }

    fn selected_contract(&self) -> Option<&ContractSummary> {
        let id = self.selected.as_ref()?;
        self.snapshot.contracts.iter().find(|c| &c.contract_id.0 == id)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::StoreUri(v) => self.store_uri = v,
            Message::User(v) => self.user = v,
            Message::Password(v) => self.password = v,
            Message::Submission(v) => self.submission = v,
            Message::Connect => {
                self.connecting = true;
                self.store = None;
                self.error = None;
                return Task::perform(
                    ledger::connect(self.store_uri.clone(), self.user.clone(), self.password.clone()),
                    Message::Connected);
            }
            Message::Connected(r) => {
                self.connecting = false;
                match r {
                    Ok(store) => {
                        self.store = Some(store);
                        self.loading = false;
                        return self.load();
                    }
                    Err(e) => self.error = Some(format!("connect: {e}")),
                }
            }
            Message::Refresh => return self.load(),
            Message::Loaded(r) => {
                self.loading = false;
                match r {
                    Ok(s) => {
                        self.error = None;
                        if self.act_as.as_ref().is_none_or(|p| !s.parties.contains(p)) {
                            self.act_as = s.parties.first().cloned();
                        }
                        self.snapshot = s;
                    }
                    Err(e) => self.error = Some(format!("read: {e}")),
                }
            }
            Message::AutoRefresh(on) => self.auto_refresh = on,
            Message::Tab(t) => self.tab = t,
            Message::ShowArchived(on) => self.show_archived = on,
            Message::Filter(v) => self.filter = v,
            Message::Select(id) => {
                self.selected = Some(id);
                self.result = None;
                if self.kind == Kind::Create { self.kind = Kind::Exercise; }
            }
            Message::ActAs(p) => self.act_as = Some(p),
            Message::Kind(k) => {
                self.kind = k;
                self.result = None;
            }
            Message::Choice(v) => self.choice = v,
            Message::Module(v) => self.module = v,
            Message::Template(v) => self.template = v,
            Message::Target(v) => self.target_domain = Some(v),
            Message::Args(a) => self.args.perform(a),
            Message::CopyPayload => {
                if let Some(c) = self.selected_contract() {
                    let (m, t, text) = (c.code_ref.module.clone(), c.code_ref.name.clone(), format_fields(&c.arguments));
                    self.module = m;
                    self.template = t;
                    self.args = text_editor::Content::with_text(&text);
                    self.kind = Kind::Create;
                }
            }
            Message::Submit => {
                let Some(act_as) = self.act_as.clone() else {
                    self.result = Some(Err("pick a party to act as".into()));
                    return Task::none();
                };
                if self.submission.trim().is_empty() {
                    self.result = Some(Err("set the submission service's address".into()));
                    return Task::none();
                }
                let endpoint = self.submission.trim().to_string();
                let task = match self.kind {
                    Kind::Create => Task::perform(ledger::submit(endpoint, act_as,
                        CommandSpec::Create { module: self.module.clone(), template: self.template.clone() },
                        self.args.text(), None), Message::Submitted),
                    Kind::Exercise => {
                        let Some(c) = self.selected_contract() else {
                            self.result = Some(Err("select a contract to exercise".into()));
                            return Task::none();
                        };
                        let spec = CommandSpec::Exercise { target: c.contract_id.0.clone(), choice: self.choice.clone() };
                        // A request with inputs routes to their domain, so naming it is redundant.
                        Task::perform(ledger::submit(endpoint, act_as, spec, self.args.text(), None), Message::Submitted)
                    }
                    Kind::Reassign => {
                        let (Some(c), Some(target)) = (self.selected_contract(), self.target_domain.clone()) else {
                            self.result = Some(Err("select a contract and a target domain".into()));
                            return Task::none();
                        };
                        Task::perform(ledger::reassign(endpoint, act_as, c.contract_id.0.clone(), target), Message::Submitted)
                    }
                };
                self.submitting = true;
                self.result = None;
                return task;
            }
            Message::Submitted(r) => {
                self.submitting = false;
                self.result = Some(r);
                return self.load();
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let body: Element<'_, Message> = if self.store.is_some() {
            row![
                container(self.list()).width(Length::FillPortion(3)),
                rule::vertical(1),
                container(scrollable(self.side()).spacing(4)).width(Length::FillPortion(2)),
            ].spacing(12).height(Fill).into()
        } else {
            container(text(if self.connecting { "connecting…" } else {
                "Connect to a participant's store to begin. The Layer 3 demo prints both addresses."
            }).style(text::secondary)).center(Fill).into()
        };
        column![self.connection_bar(), self.status_bar(), rule::horizontal(1), body]
            .spacing(10).padding(14).into()
    }

    fn connection_bar(&self) -> Element<'_, Message> {
        let connect = button(if self.store.is_some() { "Reconnect" } else { "Connect" })
            .on_press_maybe((!self.connecting).then_some(Message::Connect));
        row![
            labelled("store", text_input("neo4j://127.0.0.1:7787", &self.store_uri)
                .on_input(Message::StoreUri).on_submit(Message::Connect).width(Length::FillPortion(3))),
            labelled("user", text_input("neo4j", &self.user).on_input(Message::User).width(Length::FillPortion(1))),
            labelled("password", text_input("password", &self.password).secure(true)
                .on_input(Message::Password).on_submit(Message::Connect).width(Length::FillPortion(1))),
            labelled("submission", text_input("http://127.0.0.1:PORT", &self.submission)
                .on_input(Message::Submission).width(Length::FillPortion(3))),
            connect,
        ].spacing(10).align_y(iced::Center).into()
    }

    fn status_bar(&self) -> Element<'_, Message> {
        let domains: Element<'_, Message> = if self.snapshot.domains.is_empty() {
            text(if self.store.is_some() { "no domain applied yet" } else { "" }).style(text::secondary).into()
        } else {
            row(self.snapshot.domains.iter().map(|d| {
                container(text(format!("{}  @ {}", d.domain, d.applied_seq)).font(Font::MONOSPACE).size(13))
                    .padding([3, 8]).style(container::rounded_box).into()
            })).spacing(6).into()
        };
        let mut bar = row![text("domains").style(text::secondary), domains, space::horizontal()]
            .spacing(10).align_y(iced::Center);
        if let Some(e) = &self.error {
            bar = bar.push(text(e).style(text::danger).size(13));
        }
        bar.push(checkbox(self.auto_refresh).label("auto refresh").on_toggle(Message::AutoRefresh))
            .push(button("Refresh").style(button::secondary)
                .on_press_maybe(self.store.is_some().then_some(Message::Refresh)))
            .into()
    }

    fn list(&self) -> Element<'_, Message> {
        let s = &self.snapshot;
        let active = s.contracts.iter().filter(|c| c.state != ContractState::Archived).count();
        let tab = |label: String, t: Tab| {
            button(text(label)).style(if self.tab == t { button::primary } else { button::text })
                .on_press(Message::Tab(t))
        };
        let tabs = row![
            tab(format!("Contracts ({active})"), Tab::Contracts),
            tab(format!("Transactions ({})", s.transactions.len()), Tab::Transactions),
            tab(format!("Topology ({})", s.topology.len()), Tab::Topology),
            space::horizontal(),
            text_input("filter", &self.filter).on_input(Message::Filter).width(220),
        ].spacing(6).align_y(iced::Center);
        let needle = self.filter.to_lowercase();
        let keep = |line: &str| needle.is_empty() || line.to_lowercase().contains(&needle);

        let content: Element<'_, Message> = match self.tab {
            Tab::Contracts => {
                let rows = s.contracts.iter()
                    .filter(|c| self.show_archived || c.state != ContractState::Archived)
                    .map(|c| (c, contract_line(c)))
                    .filter(|(_, line)| keep(line))
                    .map(|(c, line)| {
                        let chosen = self.selected.as_deref() == Some(c.contract_id.0.as_str());
                        button(text(line).font(Font::MONOSPACE).size(13)).width(Fill)
                            .style(if chosen { button::primary } else { button::text })
                            .on_press(Message::Select(c.contract_id.0.clone())).into()
                    });
                column![
                    checkbox(self.show_archived).label("show archived").on_toggle(Message::ShowArchived),
                    scrollable(column(rows).spacing(2)).height(Fill),
                ].spacing(8).into()
            }
            Tab::Transactions => lines(s.transactions.iter().map(|t| {
                let roots = t.roots.iter().map(root_line).collect::<Vec<_>>().join("; ");
                format!("{:>5}  {:<10} {:<24} {}", t.offset, t.domain.as_deref().unwrap_or("-"),
                    t.submitters.iter().map(|p| short_party(p)).collect::<Vec<_>>().join(","),
                    if roots.is_empty() { "(no action witnessed)".into() } else { roots })
            }).filter(|l| keep(l))),
            Tab::Topology => lines(s.topology.iter().map(|t| {
                let what = match t.mapping.as_str() {
                    "member" => format!("member {}", t.member_id.as_deref().unwrap_or("?")),
                    "hosting" => format!("hosting {} on {}", t.party.as_deref().unwrap_or("?"),
                        t.participant.as_deref().unwrap_or("?")),
                    "party_key" => format!("party key of {}", t.party.as_deref().unwrap_or("?")),
                    other => other.to_string(),
                };
                // A position only tells two transactions of one sequence apart.
                let at = if t.position == 0 { t.offset.to_string() } else { format!("{}.{}", t.offset, t.position) };
                format!("{:<10} seq {at:<6} {:<7} serial {:<3} {what}", t.domain, t.op, t.serial)
            }).filter(|l| keep(l))),
        };
        column![tabs, content].spacing(10).into()
    }

    fn side(&self) -> Element<'_, Message> {
        let mut side = column![].spacing(10).padding([0, 6]);
        match self.selected_contract() {
            Some(c) => {
                side = side.push(text(format!("{}:{}", c.code_ref.module, c.code_ref.name)).size(20));
                side = side.push(mono(c.contract_id.0.clone()));
                let state = match &c.state {
                    ContractState::Active => "active".to_string(),
                    ContractState::Archived => "archived".to_string(),
                    ContractState::InTransit { target } => format!("in transit to {target}"),
                };
                side = side.push(field("state", state))
                    .push(field("domain", format!("{} at {}", c.domain.as_deref().unwrap_or("-"), c.offset)))
                    .push(field("signatories", c.signatories.join(", ")))
                    .push(field("observers", if c.observers.is_empty() { "-".into() } else { c.observers.join(", ") }));
                side = side.push(text("payload").style(text::secondary));
                side = side.push(container(column(c.arguments.0.iter()
                    .map(|(k, v)| mono(format!("{k} = {}", format_scalar(v))).into())).spacing(2))
                    .padding(8).width(Fill).style(container::rounded_box));
                side = side.push(button("Copy payload into a create").style(button::secondary)
                    .on_press(Message::CopyPayload));
            }
            None => side = side.push(text("Select a contract to see it and act on it.").style(text::secondary)),
        }
        side.push(rule::horizontal(1)).push(self.command_form()).into()
    }

    fn command_form(&self) -> Element<'_, Message> {
        let kind = |label: &'static str, k: Kind| {
            button(label).style(if self.kind == k { button::primary } else { button::secondary })
                .on_press(Message::Kind(k))
        };
        let mut form = column![
            text("Command").size(18),
            row![kind("Exercise", Kind::Exercise), kind("Create", Kind::Create), kind("Reassign", Kind::Reassign)].spacing(6),
            labelled("act as", pick_list(self.snapshot.parties.as_slice(), self.act_as.as_ref(), Message::ActAs)
                .placeholder("party").width(Fill)),
        ].spacing(8);
        form = match self.kind {
            Kind::Exercise => form
                .push(labelled("choice", text_input("Transfer", &self.choice).on_input(Message::Choice)))
                .push(self.args_editor()),
            Kind::Create => form
                .push(labelled("module", text_input("iou", &self.module).on_input(Message::Module)))
                .push(labelled("template", text_input("Iou", &self.template).on_input(Message::Template)))
                .push(self.args_editor()),
            Kind::Reassign => {
                let domains: Vec<String> = self.snapshot.domains.iter().map(|d| d.domain.clone()).collect();
                form.push(labelled("to domain", pick_list(domains, self.target_domain.clone(), Message::Target)
                    .placeholder("domain").width(Fill)))
            }
        };
        let ready = !self.submitting && match self.kind {
            Kind::Exercise => self.selected.is_some() && !self.choice.trim().is_empty(),
            Kind::Create => !self.module.trim().is_empty() && !self.template.trim().is_empty(),
            Kind::Reassign => self.selected.is_some() && self.target_domain.is_some(),
        };
        form = form.push(button(if self.submitting { "Submitting…" } else { "Submit" })
            .on_press_maybe(ready.then_some(Message::Submit)));
        match &self.result {
            Some(Ok(r)) => form = form.push(text(r.clone()).style(text::success)),
            Some(Err(e)) => form = form.push(text(e.clone()).style(text::danger)),
            None => {}
        }
        form.into()
    }

    fn args_editor(&self) -> Element<'_, Message> {
        column![
            text("arguments, one `name = value` per line").style(text::secondary).size(13),
            // A party or contract id is one long word, so a line breaks inside it rather than
            // running past the editor's edge.
            text_editor(&self.args).on_action(Message::Args).font(Font::MONOSPACE).height(140)
                .wrapping(Wrapping::WordOrGlyph)
                .placeholder("owner = alice::1220…\namount = 100\ntags = [a, b]"),
        ].spacing(4).into()
    }
}

fn labelled<'a>(label: &'a str, input: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    column![text(label).size(12).style(text::secondary), input.into()].spacing(2).into()
}

fn field<'a>(label: &'a str, value: String) -> Element<'a, Message> {
    row![text(label).width(100).style(text::secondary), text(value).wrapping(Wrapping::WordOrGlyph)]
        .spacing(8).into()
}

fn mono<'a>(s: String) -> iced::widget::Text<'a> {
    text(s).font(Font::MONOSPACE).size(13).wrapping(Wrapping::WordOrGlyph)
}

fn lines<'a>(lines: impl Iterator<Item = String>) -> Element<'a, Message> {
    scrollable(column(lines.map(|l| mono(l).into())).spacing(4)).height(Fill).into()
}

/// The name of a `name::fingerprint` id, with the fingerprint cut to eight characters.
fn short_party(p: &str) -> String {
    match p.split_once("::") {
        Some((name, fp)) if fp.len() > 8 => format!("{name}::{}…", &fp[..8]),
        _ => p.to_string(),
    }
}

fn short_id(id: &str) -> String {
    if id.len() > 12 { format!("{}…", &id[..12]) } else { id.to_string() }
}

fn contract_line(c: &ContractSummary) -> String {
    let state = match &c.state {
        ContractState::Active => "".to_string(),
        ContractState::Archived => "  [archived]".to_string(),
        ContractState::InTransit { target } => format!("  [→ {target}]"),
    };
    format!("{:<22} {}  {:<10} {}{state}", format!("{}:{}", c.code_ref.module, c.code_ref.name),
        short_id(&c.contract_id.0), c.domain.as_deref().unwrap_or("-"),
        c.signatories.iter().map(|p| short_party(p)).collect::<Vec<_>>().join(","))
}

fn root_line(r: &RootAction) -> String {
    match r {
        RootAction::Create { code_ref, contract_id } =>
            format!("create {}:{} {}", code_ref.module, code_ref.name, short_id(contract_id)),
        RootAction::Exercise { choice, archives, target } => format!("exercise {choice} on {}{}",
            target.as_deref().map(short_id).unwrap_or_else(|| "(unseen)".into()),
            if *archives { ", archiving it" } else { "" }),
        RootAction::Fetch { target } =>
            format!("fetch {}", target.as_deref().map(short_id).unwrap_or_else(|| "(unseen)".into())),
    }
}
