//! Who `jira_assign` (MCP-11) means. Agents name a person as people do, by
//! name or address; Jira wants the account id of one of the people its
//! project lets hold the ticket (`assignable`, in `detail.rs`).

use super::detail::Person;
use crate::error::{Error, Result};

/// The one person `who` names among the `found` Jira matched it to. Several
/// matches and none exact is an error that lists them: picking one would
/// give the ticket to a stranger.
pub fn the_one<'a>(who: &str, found: &'a [Person]) -> Result<&'a Person> {
    let wanted = who.trim();
    let exact: Vec<&Person> =
        found.iter().filter(|p| p.account_id == wanted || p.name.eq_ignore_ascii_case(wanted)).collect();
    match (exact.as_slice(), found) {
        ([one], _) => Ok(one),
        ([], [one]) => Ok(one),
        (_, []) => Err(Error::NotFound(format!("nobody who can be assigned this ticket matches {wanted}"))),
        _ => Err(Error::Other(format!(
            "{wanted} matches several people; name one of: {}",
            found.iter().map(|p| format!("{} ({})", p.name, p.account_id)).collect::<Vec<_>>().join(", ")
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: &str, name: &str) -> Person {
        Person { account_id: id.into(), name: name.into() }
    }

    #[test]
    fn a_full_name_or_an_id_picks_its_person_among_partial_matches() {
        let found = [person("a1", "Artem Iliasov"), person("a2", "Artem Smith")];
        assert_eq!(the_one("artem iliasov", &found).unwrap().account_id, "a1");
        assert_eq!(the_one("a2", &found).unwrap().account_id, "a2");
    }

    #[test]
    fn one_match_is_taken_even_by_email_address() {
        // Jira matches an address, but does not always show it back.
        assert_eq!(the_one("artem@acme.test", &[person("a1", "Artem Iliasov")]).unwrap().account_id, "a1");
    }

    #[test]
    fn an_unclear_name_is_refused_with_the_people_it_could_mean() {
        let found = [person("a1", "Artem Iliasov"), person("a2", "Artem Smith")];
        let err = the_one("Artem", &found).unwrap_err().to_string();
        assert!(err.contains("Artem Iliasov (a1)") && err.contains("Artem Smith (a2)"), "{err}");
        assert!(the_one("Nobody", &[]).is_err());
    }
}
