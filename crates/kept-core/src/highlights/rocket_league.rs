//! Rocket League tells programs on the same PC what happens in a match.
//! See <https://www.rocketleague.com/developer/stats-api>.
//!
//! Plays come from the scoreboard, which only counts what really happened. The game's other
//! messages are sent again while a goal is replayed.

use super::Play;
use crate::settings::RocketLeaguePlays;
use serde_json::Value;

/// Far more than any message needs.
const MOST: usize = 1 << 20;
/// Bots all share this one.
const NOBODY: &str = "Unknown|0|0";

/// What arrived is not what the game sends.
#[derive(Debug, PartialEq, Eq)]
pub struct Broken;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Who {
    name: String,
    team: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Score {
    goals: i64,
    assists: i64,
    saves: i64,
    demos: i64,
}

struct Player {
    who: Who,
    score: Score,
    /// How sure it is that this is the person at the PC.
    votes: u32,
}

pub struct RocketLeague {
    wanted: RocketLeaguePlays,
    unread: Vec<u8>,
    players: Vec<Player>,
    match_id: String,
    replay: bool,
    /// The person at the PC, as seen in earlier matches.
    id: Option<String>,
}

fn number(v: &Value, key: &str) -> i64 {
    v[key].as_f64().unwrap_or(0.0) as i64
}

fn who(v: &Value) -> Option<Who> {
    let name = v["Name"].as_str().filter(|n| !n.is_empty())?;
    Some(Who { name: name.into(), team: number(v, "TeamNum") })
}

impl RocketLeague {
    pub fn new(wanted: RocketLeaguePlays) -> Self {
        Self { wanted, unread: vec![], players: vec![], match_id: String::new(), replay: false, id: None }
    }

    /// Call this when the connection starts again.
    pub fn restart(&mut self) {
        self.unread.clear();
        self.new_match();
    }

    /// Takes what the game sent, in pieces of any size, and returns the player's own plays.
    pub fn read(&mut self, bytes: &[u8]) -> Result<Vec<Play>, Broken> {
        self.unread.extend_from_slice(bytes);
        let unread = std::mem::take(&mut self.unread);
        let mut all = serde_json::Deserializer::from_slice(&unread).into_iter::<Value>();
        let (mut plays, mut used) = (vec![], 0);
        loop {
            match all.next() {
                Some(Ok(v)) => {
                    used = all.byte_offset();
                    self.message(&v, &mut plays);
                }
                Some(Err(e)) if !e.is_eof() => return Err(Broken),
                _ => break,
            }
        }
        if unread.len() - used > MOST {
            return Err(Broken);
        }
        self.unread = unread[used..].to_vec();
        Ok(plays)
    }

    fn message(&mut self, v: &Value, plays: &mut Vec<Play>) {
        // The game sends the data as text with JSON inside.
        let inner = v["Data"].as_str().and_then(|t| serde_json::from_str(t).ok());
        let data = inner.as_ref().unwrap_or(&v["Data"]);
        match v["Event"].as_str().unwrap_or_default() {
            "UpdateState" => self.update(data, plays),
            "StatfeedEvent" => {
                let name = data["EventName"].as_str().unwrap_or_default().to_lowercase();
                let mine = who(&data["MainTarget"]).is_some_and(|w| self.me().is_some_and(|p| p.who == w));
                if name.contains("epicsave") && mine && !self.replay && self.wanted.saves {
                    plays.push(Play::EpicSave);
                }
            }
            "GoalReplayStart" => self.replay = true,
            "GoalReplayEnd" | "CountdownBegin" | "RoundStarted" => self.replay = false,
            "MatchCreated" | "MatchInitialized" | "MatchDestroyed" => self.new_match(),
            _ => {}
        }
    }

    fn new_match(&mut self) {
        self.players.clear();
        self.replay = false;
    }

    fn me(&self) -> Option<&Player> {
        self.players.iter().filter(|p| p.votes > 0).max_by_key(|p| p.votes)
    }

    fn update(&mut self, data: &Value, plays: &mut Vec<Play>) {
        let match_id = data["MatchGuid"].as_str().unwrap_or_default();
        if match_id != self.match_id {
            self.new_match();
            self.match_id = match_id.into();
        }
        let game = &data["Game"];
        self.replay = game["bReplay"] == true;
        let list = data["Players"].as_array().map(Vec::as_slice).unwrap_or_default();
        if !self.replay {
            self.vote(list, who(&game["Target"]));
        }
        let me = self.me().map(|p| p.who.clone());
        for v in list {
            let Some(who) = who(v) else { continue };
            let new = Score {
                goals: number(v, "Goals"),
                assists: number(v, "Assists"),
                saves: number(v, "Saves"),
                demos: number(v, "Demos"),
            };
            // `vote` has added everyone, except during a replay.
            let Some(p) = self.players.iter_mut().find(|p| p.who == who) else { continue };
            let old = std::mem::replace(&mut p.score, new);
            if me.as_ref() != Some(&who) || self.replay {
                continue;
            }
            let id = v["PrimaryId"].as_str().filter(|id| *id != NOBODY);
            self.id = id.map(String::from).or(self.id.take());
            let w = &self.wanted;
            let mut add = |on: bool, count: i64, play: Play| {
                // No more than a few can happen between two messages.
                let count = if on { count.clamp(0, 5) } else { 0 };
                plays.extend((0..count).map(|_| play));
            };
            add(w.demolitions, new.demos - old.demos, Play::Demolition);
            add(w.assists, new.assists - old.assists, Play::Assist);
            add(w.saves, new.saves - old.saves, Play::Save);
            let goal = if game["bOvertime"] == true { Play::OvertimeGoal } else { Play::Goal };
            add(w.goals, new.goals - old.goals, goal);
            add(w.goals && old.goals < 3 && new.goals >= 3, 1, Play::HatTrick);
        }
    }

    /// The game does not say who is at the PC. While playing, the camera follows their car. It
    /// also sends the boost of their own team only, so a single one is theirs.
    fn vote(&mut self, list: &[Value], target: Option<Who>) {
        let with_boost = list.iter().filter(|v| v.get("Boost").is_some()).count();
        for v in list {
            let Some(who) = who(v) else { continue };
            let known = self.id.is_some() && v["PrimaryId"].as_str() == self.id.as_deref();
            let votes = if target.as_ref() == Some(&who) { 10 } else { 0 }
                + if known { 5 } else { 0 }
                + u32::from(with_boost == 1 && v.get("Boost").is_some());
            match self.players.iter_mut().find(|p| p.who == who) {
                Some(p) => p.votes = p.votes.saturating_add(votes),
                None => {
                    let score = Score {
                        goals: number(v, "Goals"),
                        assists: number(v, "Assists"),
                        saves: number(v, "Saves"),
                        demos: number(v, "Demos"),
                    };
                    self.players.push(Player { who, score, votes });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn game() -> RocketLeague {
        RocketLeague::new(RocketLeaguePlays { on: true, demolitions: true, ..Default::default() })
    }

    /// Like the game's own message. `me` is followed by the camera.
    fn state(target: &str, extra: Value, scores: &[(&str, i64, [i64; 4])]) -> Value {
        let players: Vec<_> = scores
            .iter()
            .map(|(name, team, [goals, assists, saves, demos])| {
                json!({"Name": name, "PrimaryId": format!("Epic|{name}|0"), "Shortcut": 1, "TeamNum": team,
                       "Score": 0, "Goals": goals, "Assists": assists, "Saves": saves, "Demos": demos})
            })
            .collect();
        let team = scores.iter().find(|s| s.0 == target).map_or(0, |s| s.1);
        let mut game = json!({"TimeSeconds": 180, "bHasTarget": !target.is_empty(),
                              "Target": {"Name": target, "Shortcut": 0, "TeamNum": team}});
        for (k, v) in extra.as_object().unwrap() {
            game[k] = v.clone();
        }
        json!({"Event": "UpdateState", "Data": {"MatchGuid": "A", "Players": players, "Game": game}})
    }

    fn send(g: &mut RocketLeague, v: Value) -> Vec<Play> {
        g.read(v.to_string().as_bytes()).unwrap()
    }

    #[test]
    fn only_my_plays_count() {
        let mut g = game();
        let none = json!({});
        assert_eq!(send(&mut g, state("me", none.clone(), &[("me", 0, [0; 4]), ("mate", 0, [0; 4])])), []);
        let r =
            send(&mut g, state("me", none.clone(), &[("me", 0, [1, 0, 0, 0]), ("mate", 0, [0, 1, 0, 0])]));
        assert_eq!(r, [Play::Goal]);
        let r =
            send(&mut g, state("me", none.clone(), &[("me", 0, [1, 0, 0, 0]), ("mate", 0, [2, 1, 3, 1])]));
        assert_eq!(r, []);
        let r = send(&mut g, state("me", none, &[("me", 0, [1, 1, 1, 1]), ("mate", 0, [2, 1, 3, 1])]));
        assert_eq!(r, [Play::Demolition, Play::Assist, Play::Save]);
    }

    #[test]
    fn someone_else_with_my_name_is_not_me() {
        let mut g = game();
        send(&mut g, state("me", json!({}), &[("me", 0, [0; 4]), ("me", 1, [0; 4])]));
        let r = send(&mut g, state("me", json!({}), &[("me", 0, [0; 4]), ("me", 1, [1, 0, 0, 0])]));
        assert_eq!(r, []);
    }

    #[test]
    fn replays_and_cameras_on_others_change_nothing() {
        let mut g = game();
        for _ in 0..5 {
            send(&mut g, state("me", json!({}), &[("me", 0, [0; 4]), ("foe", 1, [0; 4])]));
        }
        send(&mut g, state("foe", json!({}), &[("me", 0, [0; 4]), ("foe", 1, [1, 0, 0, 0])]));
        let replay = json!({"bReplay": true});
        let r = send(&mut g, state("foe", replay, &[("me", 0, [1, 0, 0, 0]), ("foe", 1, [2, 0, 0, 0])]));
        assert_eq!(r, []);
        let r = send(&mut g, state("me", json!({}), &[("me", 0, [2, 0, 0, 0]), ("foe", 1, [2, 0, 0, 0])]));
        assert_eq!(r, [Play::Goal]);
    }

    #[test]
    fn epic_saves_count_once_and_not_in_replays() {
        let mut g = game();
        let feed = |who: &str| {
            json!({"Event": "StatfeedEvent", "Data": {"MatchGuid": "A", "EventName": "EpicSave",
            "Type": "Parada épica", "MainTarget": {"Name": who, "Shortcut": 1, "TeamNum": 0}}})
        };
        assert_eq!(send(&mut g, feed("me")), [], "nobody is known yet");
        send(&mut g, state("me", json!({}), &[("me", 0, [0; 4]), ("mate", 0, [0; 4])]));
        assert_eq!(send(&mut g, feed("me")), [Play::EpicSave]);
        assert_eq!(send(&mut g, feed("mate")), []);
        send(&mut g, json!({"Event": "GoalReplayStart", "Data": {}}));
        assert_eq!(send(&mut g, feed("me")), []);
        send(&mut g, json!({"Event": "CountdownBegin", "Data": {}}));
        assert_eq!(send(&mut g, feed("me")), [Play::EpicSave]);
    }

    #[test]
    fn a_new_match_starts_from_nothing() {
        let mut g = game();
        send(&mut g, state("me", json!({}), &[("me", 0, [2, 0, 0, 0])]));
        send(&mut g, json!({"Event": "MatchDestroyed", "Data": {"MatchGuid": "A"}}));
        // Joining a match that is already going on.
        assert_eq!(send(&mut g, state("me", json!({}), &[("me", 1, [3, 0, 0, 0])])), []);
        assert_eq!(send(&mut g, state("me", json!({}), &[("me", 1, [4, 0, 0, 0])])), [Play::Goal]);
    }

    #[test]
    fn overtime_goals_and_hat_tricks_are_special() {
        let mut g = game();
        send(&mut g, state("me", json!({}), &[("me", 0, [2, 0, 0, 0])]));
        let r = send(&mut g, state("me", json!({"bOvertime": true}), &[("me", 0, [3, 0, 0, 0])]));
        assert_eq!(r, [Play::OvertimeGoal, Play::HatTrick]);
    }

    #[test]
    fn without_a_camera_the_only_boost_or_a_known_id_is_mine() {
        let mut g = game();
        let duel = |goals| {
            let mut v = state("", json!({}), &[("foe", 1, [0; 4]), ("me", 0, [goals, 0, 0, 0])]);
            v["Data"]["Players"][1]["Boost"] = json!(33);
            v
        };
        send(&mut g, duel(0));
        assert_eq!(send(&mut g, duel(1)), [Play::Goal]);
        // In the next match there are teammates, so the boost says nothing.
        send(&mut g, json!({"Event": "MatchDestroyed", "Data": {}}));
        send(&mut g, state("", json!({}), &[("mate", 0, [0; 4]), ("me", 0, [0; 4])]));
        let r = send(&mut g, state("", json!({}), &[("mate", 0, [0; 4]), ("me", 0, [1, 0, 0, 0])]));
        assert_eq!(r, [Play::Goal]);
    }

    #[test]
    fn plays_that_are_off_are_left_out() {
        let mut g = RocketLeague::new(RocketLeaguePlays { goals: false, ..Default::default() });
        send(&mut g, state("me", json!({}), &[("me", 0, [0; 4])]));
        assert_eq!(send(&mut g, state("me", json!({}), &[("me", 0, [3, 0, 1, 1])])), [Play::Save]);
    }

    #[test]
    fn messages_arrive_in_any_pieces_and_with_the_data_as_text() {
        let mut g = game();
        let mut all = vec![];
        for goals in [0, 1] {
            let mut v = state("ñandú", json!({}), &[("ñandú", 0, [goals, 0, 0, 0])]);
            v["Data"] = v["Data"].to_string().into();
            all.extend(v.to_string().into_bytes());
        }
        let plays: Vec<_> = all.chunks(7).flat_map(|c| g.read(c).unwrap()).collect();
        assert_eq!(plays, [Play::Goal]);
    }

    #[test]
    fn nonsense_is_refused() {
        assert_eq!(game().read(b"HTTP/1.1 400"), Err(Broken));
        let mut g = game();
        let mut long = b"{\"a\":\"".to_vec();
        long.resize(MOST + 100, b'x');
        assert_eq!(g.read(&long), Err(Broken));
        assert_eq!(game().read(b"{\"Event\":5,\"Data\":[1]} [] {\"Event\":\"UpdateState\"}"), Ok(vec![]));
    }
}
