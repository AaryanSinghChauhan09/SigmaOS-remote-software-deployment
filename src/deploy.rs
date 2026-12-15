//! Remote software deployment model: host inventory (INI-style
//! `host ansible_host=...` groups) and playbook task lists — a
//! YAML-subset parser covering the common `hosts`/`tasks`/`name`/
//! module-args/become/tags forms used by ansible-playbook.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

// ---------- inventory ----------

/// One inventory host entry.
#[derive(Debug, Clone, Default)]
pub struct InventoryHost {
    /// Inventory name.
    pub name: String,
    /// Connection vars: ansible_host, ansible_user, ansible_port…
    pub vars: BTreeMap<String, String>,
    /// Group memberships.
    pub groups: Vec<String>,
}

/// Parsed inventory: hosts + group -> members.
#[derive(Debug, Clone, Default)]
pub struct Inventory {
    pub hosts: BTreeMap<String, InventoryHost>,
    /// group name -> member host names.
    pub groups: BTreeMap<String, Vec<String>>,
    /// group vars (from `[group:vars]` sections).
    pub group_vars: BTreeMap<String, BTreeMap<String, String>>,
}

impl Inventory {
    /// All hostnames matching a play's `hosts:` pattern.
    /// Supports `all`, `*`, group names, `!excluded`, and
    /// comma-separated unions.
    pub fn match_hosts(&self, pattern: &str) -> Vec<String> {
        let mut out = std::collections::BTreeSet::new();
        for part in pattern.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            if let Some(neg) = part.strip_prefix('!') {
                for h in self.expand(neg.trim()) {
                    out.remove(&h);
                }
            } else {
                for h in self.expand(part) {
                    out.insert(h);
                }
            }
        }
        out.into_iter().collect()
    }

    fn expand(&self, sel: &str) -> Vec<String> {
        if sel == "all" || sel == "*" {
            return self.hosts.keys().cloned().collect();
        }
        if let Some(members) = self.groups.get(sel) {
            return members.clone();
        }
        // bare hostname?
        if self.hosts.contains_key(sel) {
            return vec![sel.to_string()];
        }
        // wildcard host glob e.g. web*
        if sel.contains('*') {
            let pat = sel.replace('*', "");
            return self
                .hosts
                .keys()
                .filter(|h| h.contains(&pat))
                .cloned()
                .collect();
        }
        Vec::new()
    }
}

/// Parse an ansible INI inventory.
pub fn parse_inventory(text: &str) -> Inventory {
    let mut inv = Inventory::default();
    let mut section = String::new();
    let mut is_vars = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            is_vars = section.ends_with(":vars");
            if is_vars {
                section = section.trim_end_matches(":vars").to_string();
            }
            continue;
        }
        // key=value var lines in vars sections
        if is_vars {
            if let Some(eq) = line.find('=') {
                let k = line[..eq].trim().to_string();
                let v = line[eq + 1..].trim().to_string();
                inv.group_vars
                    .entry(section.clone())
                    .or_default()
                    .insert(k, v);
            }
            continue;
        }
        // host line: `name ansible_host=x var=y` or bare `name`
        let mut it = line.split_whitespace();
        let name = it.next().unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        let mut vars = BTreeMap::new();
        for tok in it {
            if let Some(eq) = tok.find('=') {
                vars.insert(tok[..eq].to_string(), tok[eq + 1..].to_string());
            }
        }
        let host = inv.hosts.entry(name.clone()).or_default();
        host.name = name.clone();
        host.vars.extend(vars);
        if !section.is_empty() && section != "ungrouped" {
            if !host.groups.contains(&section) {
                host.groups.push(section.clone());
            }
            inv.groups.entry(section.clone()).or_default().push(name);
        }
    }
    inv
}

// ---------- playbook ----------

/// Task module name.
#[derive(Debug, Clone, PartialEq)]
pub enum Module {
    /// apt/yum/dnf package ops.
    Package,
    /// systemd unit control.
    Systemd,
    /// file/copy/template/template ops.
    File,
    Copy,
    Template,
    Lineinfile,
    Blockinfile,
    GetUrl,
    Unarchive,
    Command,
    Shell,
    Script,
    User,
    Group,
    Service,
    Cron,
    Mount,
    Debug,
    Assert,
    Include,
    Meta,
    Unknown(String),
}

impl Module {
    pub fn parse(s: &str) -> Self {
        match s {
            "apt" | "apt-get" | "yum" | "dnf" | "pacman" | "zypper" | "apk" => Self::Package,
            "systemd" | "service" => Self::Systemd,
            "file" => Self::File,
            "copy" => Self::Copy,
            "template" => Self::Template,
            "lineinfile" => Self::Lineinfile,
            "blockinfile" => Self::Blockinfile,
            "get_url" | "uri" => Self::GetUrl,
            "unarchive" => Self::Unarchive,
            "command" => Self::Command,
            "shell" => Self::Shell,
            "script" => Self::Script,
            "user" => Self::User,
            "group" => Self::Group,
            "cron" => Self::Cron,
            "mount" => Self::Mount,
            "debug" => Self::Debug,
            "assert" => Self::Assert,
            "include" | "import_tasks" | "include_tasks" => Self::Include,
            "meta" => Self::Meta,
            other => Self::Unknown(other.to_string()),
        }
    }
}

/// One task.
#[derive(Debug, Clone, Default)]
pub struct Task {
    /// Human name.
    pub name: Option<String>,
    /// Module invoked.
    pub module: Option<Module>,
    /// Module arguments (key=value or nested map flattened).
    pub args: BTreeMap<String, String>,
    /// `become:` privilege escalation.
    pub escalate: bool,
    /// `become_user`.
    pub become_user: Option<String>,
    /// `tags:` list.
    pub tags: Vec<String>,
    /// `when:` condition kept verbatim.
    pub when: Option<String>,
    /// `register:` variable name.
    pub register: Option<String>,
    /// `notify:` handler names.
    pub notify: Vec<String>,
    /// `with_items:` list size (approximate).
    pub loop_count: Option<usize>,
    /// `changed_when`/`failed_when` kept verbatim.
    pub changed_when: Option<String>,
    pub failed_when: Option<String>,
    /// `ignore_errors` / `ignore_unreachable`.
    pub ignore_errors: bool,
    /// `delegate_to` target.
    pub delegate_to: Option<String>,
    /// `run_once`.
    pub run_once: bool,
    /// Raw line for debugging.
    pub line: usize,
}

/// One play.
#[derive(Debug, Clone, Default)]
pub struct Play {
    /// `hosts:` pattern.
    pub hosts: String,
    /// `name:` of the play.
    pub name: Option<String>,
    /// `become:` default for tasks.
    pub escalate: bool,
    /// `gather_facts:` bool.
    pub gather_facts: Option<bool>,
    /// `vars:` map.
    pub vars: BTreeMap<String, String>,
    /// `vars_files:` list.
    pub vars_files: Vec<String>,
    /// Ordered tasks.
    pub tasks: Vec<Task>,
    /// Handlers (same shape as tasks).
    pub handlers: Vec<Task>,
    /// `roles:` list.
    pub roles: Vec<String>,
}

/// Parsed playbook.
#[derive(Debug, Clone, Default)]
pub struct Playbook {
    pub plays: Vec<Play>,
}

// ---------- YAML-subset helpers ----------

/// Strip comments outside quotes.
fn strip_comment(line: &str) -> &str {
    let mut in_s = false;
    let mut in_d = false;
    for (i, c) in line.char_indices() {
        match c {
            '\'' if !in_d => in_s = !in_s,
            '"' if !in_s => in_d = !in_d,
            '#' if !in_s && !in_d && (i == 0 || line[..i].ends_with(char::is_whitespace)) => {
                return &line[..i];
            }
            _ => {}
        }
    }
    line
}

/// Parse a scalar YAML value (strip quotes, keep numbers as strings).
fn scalar(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        return s[1..s.len() - 1].to_string();
    }
    s.to_string()
}

/// Parse `key: value` or `- item` lines into (indent, kind, content).
enum Line {
    Key {
        indent: usize,
        key: String,
        val: Option<String>,
    },
    Item {
        indent: usize,
        val: String,
    },
    Blank,
}

fn classify(raw: &str) -> Line {
    let no_comment = strip_comment(raw).trim_end();
    if no_comment.trim().is_empty() {
        return Line::Blank;
    }
    let indent = raw.len() - raw.trim_start().len();
    let t = no_comment.trim_start();
    if let Some(rest) = t.strip_prefix("- ") {
        return Line::Item {
            indent,
            val: scalar(rest.trim()),
        };
    }
    if t == "-" {
        return Line::Item {
            indent,
            val: String::new(),
        };
    }
    if let Some(colon) = t.find(':') {
        let key = t[..colon].trim().to_string();
        let val = t[colon + 1..].trim();
        let val = if val.is_empty() {
            None
        } else {
            Some(scalar(val))
        };
        return Line::Key { indent, key, val };
    }
    // module-arg line like `apt: name=vim state=present` handled
    // by callers as a Key with key=module name — but bare words
    // without ':' fall through here.
    Line::Key {
        indent,
        key: scalar(t),
        val: None,
    }
}

fn parse_bool_yaml(v: &str) -> Option<bool> {
    match v.to_lowercase().as_str() {
        "true" | "yes" => Some(true),
        "false" | "no" => Some(false),
        _ => None,
    }
}

/// Parse a playbook (list of plays at top level `- hosts: ...`).
pub fn parse_playbook(text: &str) -> Result<Playbook, PlaybookError> {
    let mut pb = Playbook::default();
    let lines: Vec<Line> = text.lines().map(classify).collect();
    let mut i = 0usize;
    while i < lines.len() {
        match &lines[i] {
            Line::Item { indent, val } if *indent == 0 => {
                // `- hosts: web` — play starts with item line
                if let Some(h) = val.strip_prefix("hosts:") {
                    // `- hosts: web` form
                    let mut play = Play {
                        hosts: scalar(h.trim()),
                        ..Default::default()
                    };
                    i += 1;
                    parse_play_body(&lines, &mut i, &mut play)?;
                    pb.plays.push(play);
                } else {
                    return Err(PlaybookError::BadPlayStart { line: i + 1 });
                }
            }
            Line::Blank => i += 1,
            _ => return Err(PlaybookError::BadPlayStart { line: i + 1 }),
        }
    }
    Ok(pb)
}

/// Parse the body of a play starting at line i (after `- hosts:`).
fn parse_play_body(lines: &[Line], i: &mut usize, play: &mut Play) -> Result<(), PlaybookError> {
    // We're inside the play item; subsequent keys at indent 2 belong
    // to the play; `tasks:`/`handlers:` open task sections at indent 4.
    let mut section = Section::Play;
    while *i < lines.len() {
        match &lines[*i] {
            Line::Blank => {
                *i += 1;
            }
            Line::Item { indent, .. } if *indent == 0 => {
                // next play
                return Ok(());
            }
            Line::Key { indent, key, val } => {
                match (section, key.as_str(), *indent) {
                    (Section::Play, "hosts", _) => {
                        if let Some(v) = val {
                            play.hosts = v.clone();
                        }
                        *i += 1;
                    }
                    (Section::Play, "name", _) => {
                        play.name = val.clone();
                        *i += 1;
                    }
                    (Section::Play, "become", _) => {
                        play.escalate = val.as_deref().and_then(parse_bool_yaml).unwrap_or(true);
                        *i += 1;
                    }
                    (Section::Play, "gather_facts", _) => {
                        play.gather_facts = val.as_deref().and_then(parse_bool_yaml);
                        *i += 1;
                    }
                    (Section::Play, "vars", 2) if val.is_none() => {
                        *i += 1;
                        parse_map(lines, i, 4, &mut play.vars)?;
                    }
                    (Section::Play, "vars_files", 2) if val.is_none() => {
                        *i += 1;
                        parse_list(lines, i, 4, &mut play.vars_files)?;
                    }
                    (Section::Play, "roles", 2) if val.is_none() => {
                        *i += 1;
                        parse_list(lines, i, 4, &mut play.roles)?;
                    }
                    (Section::Play, "tasks" | "handlers", 2) if val.is_none() => {
                        let is_handlers = key == "handlers";
                        *i += 1;
                        let tasks = if is_handlers {
                            &mut play.handlers
                        } else {
                            &mut play.tasks
                        };
                        parse_tasks(lines, i, tasks)?;
                        section = Section::Play;
                    }
                    _ => {
                        // tolerate unknown keys by skipping their value
                        *i += 1;
                        if val.is_none() {
                            skip_block(lines, i, *indent);
                        }
                    }
                }
            }
            Line::Item { .. } => {
                // stray item inside play — skip
                *i += 1;
            }
        }
    }
    Ok(())
}

#[derive(PartialEq, Clone, Copy)]
enum Section {
    Play,
}

/// Parse `key: value` pairs at `indent` into map.
fn parse_map(
    lines: &[Line],
    i: &mut usize,
    indent: usize,
    out: &mut BTreeMap<String, String>,
) -> Result<(), PlaybookError> {
    while *i < lines.len() {
        match &lines[*i] {
            Line::Blank => *i += 1,
            Line::Key {
                indent: ind,
                key,
                val,
            } if *ind == indent => {
                out.insert(key.clone(), val.clone().unwrap_or_default());
                *i += 1;
            }
            _ => return Ok(()),
        }
    }
    Ok(())
}

/// Parse `- item` list at `indent`.
fn parse_list(
    lines: &[Line],
    i: &mut usize,
    indent: usize,
    out: &mut Vec<String>,
) -> Result<(), PlaybookError> {
    while *i < lines.len() {
        match &lines[*i] {
            Line::Blank => *i += 1,
            Line::Item { indent: ind, val } if *ind == indent => {
                out.push(val.clone());
                *i += 1;
            }
            _ => return Ok(()),
        }
    }
    Ok(())
}

/// Parse a task list: items `- name: ...` at indent 4, keys at 6,
/// module args at 8, nested lists deeper.
fn parse_tasks(lines: &[Line], i: &mut usize, out: &mut Vec<Task>) -> Result<(), PlaybookError> {
    while *i < lines.len() {
        match &lines[*i] {
            Line::Blank => *i += 1,
            Line::Item { indent, val } if *indent == 4 => {
                // `- name: foo` or `- apt:` module-first form or
                // `- include: x`
                let mut task = Task {
                    line: *i + 1,
                    ..Default::default()
                };
                if let Some((k, v)) = split_kv(val) {
                    apply_task_key(&mut task, &k, v.as_deref());
                }
                *i += 1;
                parse_task_body(lines, i, &mut task)?;
                out.push(task);
            }
            _ => return Ok(()),
        }
    }
    Ok(())
}

/// Split "key: value" or "key:" from item text.
fn split_kv(s: &str) -> Option<(String, Option<String>)> {
    let colon = s.find(':')?;
    let k = s[..colon].trim().to_string();
    let v = s[colon + 1..].trim();
    if k.is_empty() {
        return None;
    }
    Some((k, if v.is_empty() { None } else { Some(scalar(v)) }))
}

/// Parse continuation keys of a task at indent >= 6.
fn parse_task_body(lines: &[Line], i: &mut usize, task: &mut Task) -> Result<(), PlaybookError> {
    // task body indent: keys at 6; module args at 8; lists at 8.
    while *i < lines.len() {
        match &lines[*i] {
            Line::Blank => *i += 1,
            Line::Key { indent, key, val } => {
                if *indent < 6 {
                    return Ok(()); // back to play level
                }
                match key.as_str() {
                    "name" => {
                        task.name = val.clone();
                        *i += 1;
                    }
                    "become" => {
                        task.escalate = val.as_deref().and_then(parse_bool_yaml).unwrap_or(true);
                        *i += 1;
                    }
                    "become_user" => {
                        task.become_user = val.clone();
                        *i += 1;
                    }
                    "tags" => {
                        if val.is_none() {
                            *i += 1;
                            let mut tags = Vec::new();
                            parse_list(lines, i, 8, &mut tags)?;
                            task.tags = tags;
                        } else {
                            task.tags = val.as_deref().map(list_items).unwrap_or_default();
                            *i += 1;
                        }
                    }
                    "when" => {
                        task.when = val.clone();
                        *i += 1;
                    }
                    "register" => {
                        task.register = val.clone();
                        *i += 1;
                    }
                    "notify" => {
                        let mut n = Vec::new();
                        if val.is_none() {
                            *i += 1;
                            parse_list(lines, i, 8, &mut n)?;
                        } else {
                            n = val.as_deref().map(list_items).unwrap_or_default();
                            *i += 1;
                        }
                        task.notify = n;
                    }
                    "with_items" | "loop" | "with_list" | "with_dict" => {
                        if val.is_none() {
                            *i += 1;
                            let mut items = Vec::new();
                            parse_list(lines, i, 8, &mut items)?;
                            task.loop_count = Some(items.len());
                        } else {
                            task.loop_count = Some(1);
                            *i += 1;
                        }
                    }
                    "changed_when" | "failed_when" => {
                        if key == "changed_when" {
                            task.changed_when = val.clone();
                        } else {
                            task.failed_when = val.clone();
                        }
                        *i += 1;
                    }
                    "ignore_errors" | "ignore_unreachable" => {
                        task.ignore_errors =
                            val.as_deref().and_then(parse_bool_yaml).unwrap_or(true);
                        *i += 1;
                    }
                    "delegate_to" => {
                        task.delegate_to = val.clone();
                        *i += 1;
                    }
                    "run_once" => {
                        task.run_once = val.as_deref().and_then(parse_bool_yaml).unwrap_or(true);
                        *i += 1;
                    }
                    "vars" => {
                        *i += 1;
                        if val.is_none() {
                            parse_map(lines, i, 8, &mut task.args)?;
                        }
                    }
                    // module invocation: `apt:` / `systemd:` / `command:`
                    other => {
                        let module = Module::parse(other);
                        task.module = Some(module);
                        if val.is_some() {
                            // inline form: `apt: name=x state=y`
                            for tok in val.as_deref().unwrap_or("").split_whitespace() {
                                if let Some(eq) = tok.find('=') {
                                    task.args
                                        .insert(tok[..eq].to_string(), tok[eq + 1..].to_string());
                                }
                            }
                            *i += 1;
                        } else {
                            // block form at indent 8
                            *i += 1;
                            parse_task_args(lines, i, task)?;
                        }
                    }
                }
            }
            Line::Item { indent, val } => {
                if *indent >= 8 {
                    // item inside args (e.g. with_items entries) — skip
                    *i += 1;
                    let _ = val;
                } else {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

/// Parse module args block: `name: value` at indent 8, or
/// `key=value` free-form lines.
fn parse_task_args(lines: &[Line], i: &mut usize, task: &mut Task) -> Result<(), PlaybookError> {
    while *i < lines.len() {
        match &lines[*i] {
            Line::Blank => *i += 1,
            Line::Key { indent, key, val } if *indent >= 8 => {
                if let Some(v) = val {
                    task.args.insert(key.clone(), v.clone());
                } else {
                    // nested block — flatten one level with dotted key
                    *i += 1;
                    let mut nested = BTreeMap::new();
                    parse_map(lines, i, indent + 2, &mut nested)?;
                    for (k, v) in nested {
                        task.args.insert(format!("{key}.{k}"), v);
                    }
                    continue;
                }
                *i += 1;
            }
            _ => return Ok(()),
        }
    }
    Ok(())
}

/// Split a possibly flow-style list `[a, b]` or comma string into items.
fn list_items(v: &str) -> Vec<String> {
    let v = v.trim();
    let inner = v
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(v);
    inner
        .split(',')
        .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn apply_task_key(task: &mut Task, key: &str, val: Option<&str>) {
    match key {
        "name" => task.name = val.map(str::to_string),
        "become" => task.escalate = val.and_then(parse_bool_yaml).unwrap_or(true),
        "tags" => task.tags = val.map(list_items).unwrap_or_default(),
        "when" => task.when = val.map(str::to_string),
        "register" => task.register = val.map(str::to_string),
        _ => {
            let module = Module::parse(key);
            task.module = Some(module);
            if let Some(v) = val {
                for tok in v.split_whitespace() {
                    if let Some(eq) = tok.find('=') {
                        task.args
                            .insert(tok[..eq].to_string(), tok[eq + 1..].to_string());
                    }
                }
            }
        }
    }
}

fn skip_block(lines: &[Line], i: &mut usize, parent_indent: usize) {
    // skip lines indented deeper than the valueless key that opened
    // this block
    while *i < lines.len() {
        match &lines[*i] {
            Line::Blank => *i += 1,
            Line::Key { indent, .. } | Line::Item { indent, .. } => {
                if *indent <= parent_indent {
                    return;
                }
                *i += 1;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlaybookError {
    BadPlayStart { line: usize },
}

// ---------- task filtering / planning ----------

/// Apply tag filters: returns indices of tasks matching the
/// include/exclude tag spec (`tag:x`, `!tag:y`, comma lists).
pub fn filter_by_tags(tasks: &[Task], spec: &str) -> Vec<usize> {
    let mut include: Vec<String> = Vec::new();
    let mut exclude: Vec<String> = Vec::new();
    for part in spec.split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if let Some(t) = p.strip_prefix('!') {
            exclude.push(t.trim_end_matches("tag:").to_string());
        } else {
            include.push(p.trim_start_matches("tag:").to_string());
        }
    }
    tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            let tagged =
                include.is_empty() || t.tags.iter().any(|tag| include.iter().any(|i| i == tag));
            let excluded = t.tags.iter().any(|tag| exclude.iter().any(|e| e == tag));
            tagged && !excluded
        })
        .map(|(i, _)| i)
        .collect()
}

/// Render a plan summary: host -> ordered task names.
pub fn plan(pb: &Playbook, inv: &Inventory) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for play in &pb.plays {
        let hosts = inv.match_hosts(&play.hosts);
        let names: Vec<String> = play
            .tasks
            .iter()
            .map(|t| t.name.clone().unwrap_or_else(|| format!("{:?}", t.module)))
            .collect();
        for h in hosts {
            out.push((h, names.clone()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const INV: &str = "\
[web]
web1 ansible_host=10.0.0.1 ansible_user=deploy
web2 ansible_host=10.0.0.2

[db]
db1 ansible_host=10.0.0.3

[all:vars]
ansible_port=22
";

    const PLAY: &str = "\
- hosts: web
  name: Configure web tier
  become: yes
  vars:
    http_port: 80
  tasks:
    - name: Install nginx
      apt:
        name: nginx
        state: present
      become: true
      tags: [web, nginx]
    - name: Enable nginx
      systemd:
        name: nginx
        enabled: yes
        state: started
      notify: Reload nginx
    - name: Write config
      copy:
        src: nginx.conf
        dest: /etc/nginx/nginx.conf
      when: inventory_hostname == 'web1'
  handlers:
    - name: Reload nginx
      systemd:
        name: nginx
        state: reloaded
- hosts: db
  tasks:
    - command: /usr/local/bin/init-db.sh
      run_once: true
";

    #[test]
    fn inventory_parse() {
        let inv = parse_inventory(INV);
        assert_eq!(inv.hosts.len(), 3);
        assert_eq!(
            inv.match_hosts("web"),
            vec!["web1".to_string(), "web2".to_string()]
        );
        assert_eq!(
            inv.match_hosts("all"),
            vec!["db1".to_string(), "web1".to_string(), "web2".to_string()]
        );
        assert_eq!(inv.match_hosts("web,!web2"), vec!["web1".to_string()]);
        assert_eq!(inv.hosts["web1"].vars["ansible_host"], "10.0.0.1");
        assert_eq!(inv.group_vars["all"]["ansible_port"], "22");
    }

    #[test]
    fn playbook_parse() {
        let pb = parse_playbook(PLAY).unwrap();
        assert_eq!(pb.plays.len(), 2);
        let web = &pb.plays[0];
        assert_eq!(web.hosts, "web");
        assert!(web.escalate);
        assert_eq!(web.vars["http_port"], "80");
        assert_eq!(web.tasks.len(), 3);
        assert_eq!(web.handlers.len(), 1);
        let t0 = &web.tasks[0];
        assert_eq!(t0.name.as_deref(), Some("Install nginx"));
        assert_eq!(t0.module, Some(Module::Package));
        assert_eq!(t0.args["name"], "nginx");
        assert!(t0.escalate);
        assert_eq!(t0.tags, vec!["web".to_string(), "nginx".to_string()]);
        let t1 = &web.tasks[1];
        assert_eq!(t1.module, Some(Module::Systemd));
        assert_eq!(t1.notify, vec!["Reload nginx".to_string()]);
        let t2 = &web.tasks[2];
        assert!(t2.when.is_some());
        assert_eq!(t2.module, Some(Module::Copy));
        let db = &pb.plays[1];
        assert!(db.tasks[0].run_once);
    }

    #[test]
    fn plan_expansion() {
        let inv = parse_inventory(INV);
        let pb = parse_playbook(PLAY).unwrap();
        let p = plan(&pb, &inv);
        assert_eq!(p.len(), 3); // web1, web2, db1
        assert!(p.iter().any(|(h, _)| h == "web1"));
        assert!(p.iter().any(|(h, _)| h == "db1"));
    }

    #[test]
    fn tag_filter() {
        let pb = parse_playbook(PLAY).unwrap();
        let tasks = &pb.plays[0].tasks;
        let idx = filter_by_tags(tasks, "nginx");
        assert_eq!(idx, vec![0]);
        let all = filter_by_tags(tasks, "");
        assert_eq!(all.len(), 3);
    }

    #[test]
    fn bad_playbook_rejected() {
        assert!(parse_playbook("just some text\n").is_err());
    }
}
