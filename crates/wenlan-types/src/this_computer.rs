// SPDX-License-Identifier: Apache-2.0
//! Wenlan's programs talk to each other on this computer.

/// Every name Wenlan uses for this computer.
const NAMES: [&str; 3] = ["127.0.0.1", "localhost", "::1"];

/// Keep requests to this computer away from a proxy. With `HTTP_PROXY` set and
/// no `NO_PROXY`, as company and VPN tools leave it, every request to Wenlan
/// went to the proxy, and Wenlan looked stopped while it ran. Everything else
/// still uses the proxy, and programs started from here inherit the list.
/// Call it first in `main`, before another thread can read the environment.
pub fn is_reached_without_a_proxy() {
    // With no variable set, Windows takes the proxy and the hosts that skip it
    // from its own settings, and a `NO_PROXY` here would hide that list.
    let proxied = ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
    if cfg!(windows) && !proxied {
        return;
    }
    let list = with_this_computer(["NO_PROXY", "no_proxy"].map(|name| std::env::var(name).ok()));
    std::env::set_var("NO_PROXY", &list);
    std::env::set_var("no_proxy", &list);
}

/// The hosts in both spellings of the variable, then this computer. `*` is
/// every host, and curl takes it only alone.
fn with_this_computer(set: [Option<String>; 2]) -> String {
    if set.iter().flatten().any(|list| list.trim() == "*") {
        return "*".into();
    }
    let mut hosts: Vec<&str> = Vec::new();
    let listed = set.iter().flatten().flat_map(|list| list.split(','));
    for host in listed.map(str::trim).chain(NAMES) {
        if !host.is_empty() && !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    hosts.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_joins_the_hosts_already_listed() {
        assert_eq!(with_this_computer([None, None]), "127.0.0.1,localhost,::1");
        assert_eq!(
            with_this_computer([
                Some("git.corp, localhost".into()),
                Some(",git.corp,.lan".into())
            ]),
            "git.corp,localhost,.lan,127.0.0.1,::1"
        );
        assert_eq!(with_this_computer([None, Some("*".into())]), "*");
    }
}
