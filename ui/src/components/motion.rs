//! Things come from somewhere and go somewhere. This keeps the members of a
//! changing list on screen long enough to do both, and says which each is doing.
//! The movement itself is in the stylesheets.

use std::time::Duration;

use leptos::{leptos_dom::helpers::set_timeout, prelude::*};

/// Where a member of a list stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Resting,
    Arriving,
    /// Arriving where another was, and growing out of it.
    Replacing,
    Leaving,
}

/// A little longer than `--glide` and `--leave`, so that nothing is cut short.
const ARRIVAL: Duration = Duration::from_millis(420);
const DEPARTURE: Duration = Duration::from_millis(230);

/// What a list shows once its members are `now`, given what it was showing.
/// Whatever has gone stays where it stood until it has left, unless a newcomer
/// takes its place.
fn merge<K: Clone + PartialEq>(
    shown: &[(K, Phase)],
    now: &[K],
    replaces: fn(&K, &K) -> bool,
) -> Vec<(K, Phase)> {
    let mut gone: Vec<(K, Phase)> = shown
        .iter()
        .filter(|(key, _)| !now.contains(key))
        .cloned()
        .collect();
    let mut next: Vec<(K, Phase)> = now
        .iter()
        .map(|key| {
            let phase = match shown.iter().find(|(had, _)| had == key) {
                Some((_, Phase::Leaving)) => Phase::Resting,
                Some((_, phase)) => *phase,
                None => match gone
                    .iter()
                    .position(|(old, phase)| *phase != Phase::Leaving && replaces(old, key))
                {
                    Some(place) => {
                        gone.remove(place);
                        Phase::Replacing
                    }
                    None => Phase::Arriving,
                },
            };
            (key.clone(), phase)
        })
        .collect();
    for (key, _) in gone {
        let place = shown
            .iter()
            .take_while(|(had, _)| *had != key)
            .filter_map(|(had, _)| next.iter().position(|(kept, _)| kept == had))
            .last()
            .map_or(0, |before| before + 1);
        next.insert(place, (key, Phase::Leaving));
    }
    next
}

/// Follows the members of a list. What is there to begin with is simply there:
/// only later changes move.
pub fn presence<K>(keys: Memo<Vec<K>>, replaces: fn(&K, &K) -> bool) -> RwSignal<Vec<(K, Phase)>>
where
    K: Clone + PartialEq + Send + Sync + 'static,
{
    let shown = RwSignal::new(
        keys.get_untracked()
            .into_iter()
            .map(|key| (key, Phase::Resting))
            .collect::<Vec<_>>(),
    );
    Effect::new(move |_| {
        let now = keys.get();
        let before = shown.get_untracked();
        let after = merge(&before, &now, replaces);
        if after == before {
            return;
        }
        let newly = |wanted: fn(Phase) -> bool| -> Vec<K> {
            after
                .iter()
                .filter(|item| wanted(item.1) && !before.contains(item))
                .map(|item| item.0.clone())
                .collect()
        };
        let arrived = newly(|phase| matches!(phase, Phase::Arriving | Phase::Replacing));
        let left = newly(|phase| phase == Phase::Leaving);
        shown.set(after);
        if !arrived.is_empty() {
            set_timeout(
                move || {
                    shown.try_update(|all| {
                        for (key, phase) in all {
                            if *phase != Phase::Leaving && arrived.contains(key) {
                                *phase = Phase::Resting;
                            }
                        }
                    });
                },
                ARRIVAL,
            );
        }
        if !left.is_empty() {
            set_timeout(
                move || {
                    shown.try_update(|all| {
                        all.retain(|(key, phase)| *phase != Phase::Leaving || !left.contains(key));
                    });
                },
                DEPARTURE,
            );
        }
    });
    shown
}

/// Where one member stands, as it changes.
pub fn phase_of<K>(shown: RwSignal<Vec<(K, Phase)>>, key: K) -> Memo<Phase>
where
    K: Clone + PartialEq + Send + Sync + 'static,
{
    Memo::new(move |_| {
        shown.with(|all| {
            all.iter()
                .find(|(had, _)| *had == key)
                .map_or(Phase::Leaving, |(_, phase)| *phase)
        })
    })
}

/// Words that change where they stand, each new reading settling into place.
#[component]
pub fn Changing(#[prop(into)] value: Signal<String>) -> impl IntoView {
    let untouched = StoredValue::new(true);
    view! {
        <For each=move || [value.get()] key=|reading| reading.clone() let:reading>
            {
                let new = !untouched.get_value();
                untouched.set_value(false);
                view! { <span class="changing" class=("is-new", new)>{reading}</span> }
            }
        </For>
    }
}

#[cfg(test)]
mod tests {
    use super::{merge, Phase::*};

    fn never(_: &u8, _: &u8) -> bool {
        false
    }

    #[test]
    fn newcomers_arrive_and_the_rest_stay_put() {
        let shown = [(1, Resting)];
        assert_eq!(merge(&shown, &[1, 2], never), [(1, Resting), (2, Arriving)]);
    }

    #[test]
    fn what_has_gone_leaves_from_where_it_stood() {
        let shown = [(1, Resting), (2, Resting), (3, Resting)];
        assert_eq!(
            merge(&shown, &[1, 3], never),
            [(1, Resting), (2, Leaving), (3, Resting)]
        );
        assert_eq!(
            merge(&shown, &[3], never),
            [(1, Leaving), (2, Leaving), (3, Resting)]
        );
    }

    #[test]
    fn coming_back_stops_the_leaving() {
        let shown = [(1, Leaving), (2, Resting)];
        assert_eq!(merge(&shown, &[1, 2], never), [(1, Resting), (2, Resting)]);
    }

    #[test]
    fn a_successor_takes_the_place_of_what_it_replaces() {
        let shown = [(1, Resting), (9, Arriving)];
        let replaces = |old: &u8, new: &u8| *old == 9 && *new == 2;
        assert_eq!(
            merge(&shown, &[1, 2, 8], replaces),
            [(1, Resting), (2, Replacing), (8, Arriving)]
        );
    }
}
