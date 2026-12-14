//! What `fored` and `fore-robot` share: their command lines, of `--name value` options and bare
//! flags, and how they set up their threads.

use std::net::Ipv4Addr;
use std::net::SocketAddrV4;
use std::str::FromStr;

use crate::net;
use crate::rt;
use crate::rt::Priority;
use crate::rt::RtError;
use crate::wire::Model;
use crate::wire::Pose;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CliError {
    #[error("{0} needs a value after it")]
    NoValue(&'static str),
    #[error("{0} is required")]
    Missing(&'static str),
    #[error("{0} is given more than once")]
    Repeated(&'static str),
    #[error("{value:?} is not a value for {option}: expected {expected}")]
    BadValue {
        option: &'static str,
        value: String,
        expected: &'static str,
    },
    #[error("unknown argument {0:?}")]
    Unknown(String),
}

/// What an option's value looks like, for the error when one does not parse.
pub trait OptionValue: FromStr {
    const EXPECTED: &'static str;
}

impl OptionValue for u8 {
    const EXPECTED: &'static str = "a whole number from 0 to 255";
}

impl OptionValue for u16 {
    const EXPECTED: &'static str = "a whole number from 0 to 65535";
}

impl OptionValue for u32 {
    const EXPECTED: &'static str = "a whole number from 0 to 4294967295";
}

impl OptionValue for usize {
    const EXPECTED: &'static str = "a whole number";
}

impl OptionValue for f64 {
    const EXPECTED: &'static str = "a number";
}

impl OptionValue for String {
    const EXPECTED: &'static str = "any text";
}

impl OptionValue for Ipv4Addr {
    const EXPECTED: &'static str = "an IPv4 address such as 172.31.1.84";
}

impl OptionValue for Model {
    const EXPECTED: &'static str = "rebot-arm, rpo, golf-ball, golfer or target";
}

impl OptionValue for Pose {
    const EXPECTED: &'static str = "<x>,<y>,<yaw>: three finite numbers, in metres and radians";
}

impl OptionValue for Peer {
    const EXPECTED: &'static str =
        "<id>@<ipv4>[:<port>], with a unicast address and a port from 1 to 65535";
}

/// A value that does not parse. It says what a value should look like.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("expected {0}")]
pub struct Unreadable(pub &'static str);

/// The arguments not yet taken.
#[derive(Debug)]
pub struct Args(Vec<String>);

impl Args {
    /// The arguments this process was started with.
    pub fn from_env() -> Self {
        Self(std::env::args().skip(1).collect())
    }

    /// Whether `--help` or `-h` is anywhere among the arguments.
    pub fn wants_help(&self) -> bool {
        self.0
            .iter()
            .any(|argument| argument == "--help" || argument == "-h")
    }

    /// Takes every `flag`, and says whether there was one.
    ///
    /// Take flags after every option: a flag taken first would also take an option's value
    /// that is spelled the same.
    pub fn flag(&mut self, flag: &str) -> bool {
        let before = self.0.len();
        self.0.retain(|argument| argument != flag);
        self.0.len() != before
    }

    /// Takes every `option` and the value after it, in order.
    pub fn all<T: OptionValue>(&mut self, option: &'static str) -> Result<Vec<T>, CliError> {
        let mut values = Vec::new();
        while let Some(at) = self.0.iter().position(|argument| argument == option) {
            if at + 1 >= self.0.len() {
                return Err(CliError::NoValue(option));
            }
            let value = self.0.remove(at + 1);
            self.0.remove(at);
            let parsed = value.parse().map_err(|_| CliError::BadValue {
                option,
                value,
                expected: T::EXPECTED,
            })?;
            values.push(parsed);
        }
        Ok(values)
    }

    /// Takes `option` and its value. It may be given once at most.
    pub fn optional<T: OptionValue>(
        &mut self,
        option: &'static str,
    ) -> Result<Option<T>, CliError> {
        let mut values = self.all(option)?;
        match values.len() {
            0 | 1 => Ok(values.pop()),
            _ => Err(CliError::Repeated(option)),
        }
    }

    pub fn required<T: OptionValue>(&mut self, option: &'static str) -> Result<T, CliError> {
        self.optional(option)?.ok_or(CliError::Missing(option))
    }

    /// Refuses whatever no call has taken.
    pub fn finish(self) -> Result<(), CliError> {
        match self.0.into_iter().next() {
            Some(unknown) => Err(CliError::Unknown(unknown)),
            None => Ok(()),
        }
    }
}

impl FromStr for Model {
    type Err = Unreadable;

    fn from_str(name: &str) -> Result<Self, Unreadable> {
        match name {
            "rebot-arm" => Ok(Self::RebotArm),
            "rpo" => Ok(Self::Rpo),
            "golfer" => Ok(Self::Golfer),
            "target" => Ok(Self::Target),
            "golf-ball" => Ok(Self::GolfBall),
            _ => Err(Unreadable(Self::EXPECTED)),
        }
    }
}

/// A base pose written `x,y,yaw`, in metres and radians.
impl FromStr for Pose {
    type Err = Unreadable;

    fn from_str(text: &str) -> Result<Self, Unreadable> {
        let values = text
            .split(',')
            .map(|value| value.parse().ok().filter(|value: &f32| value.is_finite()))
            .collect::<Option<Vec<_>>>();
        match values.as_deref() {
            Some(&[x, y, yaw]) => Ok(Self { x, y, yaw }),
            _ => Err(Unreadable(Self::EXPECTED)),
        }
    }
}

/// Another robot's twin daemon, written `id@address` or `id@address:port`. The port is where it
/// takes pings, [`net::STATE_PORT`] unless given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peer {
    pub robot: u32,
    /// A unicast address, with a port that is not 0.
    pub address: SocketAddrV4,
}

impl FromStr for Peer {
    type Err = Unreadable;

    fn from_str(text: &str) -> Result<Self, Unreadable> {
        let unreadable = Unreadable(Self::EXPECTED);
        let (robot, address) = text.split_once('@').ok_or(unreadable)?;
        let address = match address.parse::<Ipv4Addr>() {
            Ok(ip) => SocketAddrV4::new(ip, net::STATE_PORT),
            Err(_) => address.parse().map_err(|_| unreadable)?,
        };
        let ip = address.ip();
        if address.port() == 0 || ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() {
            return Err(unreadable);
        }
        Ok(Self {
            robot: robot.parse().map_err(|_| unreadable)?,
            address,
        })
    }
}

/// Makes a panic on any thread end the whole process, after the usual message.
pub fn abort_on_panic() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        report(panic);
        std::process::abort();
    }));
}

/// Makes the calling thread `SCHED_FIFO` at `priority`.
///
/// # Errors
/// The system's refusal, on QNX. Elsewhere, as on Linux without `CAP_SYS_NICE`, `program` says
/// so on stderr and the thread stays at its own priority, with no timing promise.
pub fn set_priority(program: &str, priority: Priority) -> Result<(), RtError> {
    allowed_off_qnx(program, rt::set_fifo_priority(priority), || {
        format!("staying at priority {}", rt::current_priority())
    })
}

/// Keeps the calling thread on the CPU with this index.
///
/// # Errors
/// [`RtError::NoSuchCpu`] anywhere, and the system's refusal on QNX. Elsewhere `program` says
/// so on stderr and the thread runs on any CPU.
pub fn keep_on_cpu(program: &str, cpu: usize) -> Result<(), RtError> {
    match rt::pin_to_cpu(cpu) {
        Err(error @ RtError::NoSuchCpu { .. }) => Err(error),
        result => allowed_off_qnx(program, result, || {
            "the thread is not kept on one CPU".to_owned()
        }),
    }
}

fn allowed_off_qnx(
    program: &str,
    result: Result<(), RtError>,
    carrying_on: impl FnOnce() -> String,
) -> Result<(), RtError> {
    match result {
        Err(error) if !cfg!(target_os = "qnx") => {
            eprintln!("{program}: {}: {error}", carrying_on());
            Ok(())
        }
        result => result,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Expected {
    pub robot: u32,
    pub model: Model,
    pub base: Pose,
}

impl OptionValue for Expected {
    const EXPECTED: &'static str = "<robot>@<model>@<x>,<y>,<yaw>";
}

impl FromStr for Expected {
    type Err = Unreadable;
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bad = || Unreadable(Self::EXPECTED);
        let (robot, rest) = text.split_once('@').ok_or_else(bad)?;
        let (model, base) = rest.split_once('@').ok_or_else(bad)?;
        Ok(Self {
            robot: robot.parse().map_err(|_| bad())?,
            model: model.parse().map_err(|_| bad())?,
            base: base.parse().map_err(|_| bad())?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(arguments: &[&str]) -> Args {
        Args(
            arguments
                .iter()
                .map(|argument| (*argument).to_owned())
                .collect(),
        )
    }

    #[test]
    fn options_and_flags_are_taken_in_any_order_and_the_rest_refused() {
        let mut given = args(&[
            "--quiet", "--id", "7", "--peer", "a", "--peer", "b", "extra",
        ]);
        assert_eq!(given.required::<u32>("--id"), Ok(7));
        assert_eq!(
            given.all::<String>("--peer"),
            Ok(vec!["a".to_owned(), "b".to_owned()])
        );
        assert_eq!(given.optional::<u32>("--cell"), Ok(None));
        assert!(given.flag("--quiet"));
        assert!(!given.flag("--quiet"));
        assert_eq!(given.finish(), Err(CliError::Unknown("extra".to_owned())));
    }

    #[test]
    fn option_takes_the_next_argument_even_if_it_starts_with_a_dash() {
        let mut given = args(&["--base", "-1.7,0,0"]);
        assert_eq!(
            given.required::<Pose>("--base"),
            Ok(Pose {
                x: -1.7,
                y: 0.,
                yaw: 0.
            })
        );
        assert_eq!(given.finish(), Ok(()));
    }

    #[test]
    fn option_takes_a_value_spelled_as_a_flag_when_it_is_taken_first() {
        let mut given = args(&["--name", "--quiet"]);
        assert_eq!(given.required::<String>("--name"), Ok("--quiet".to_owned()));
        assert!(!given.flag("--quiet"));
    }

    #[test]
    fn a_single_valued_option_given_twice_is_refused() {
        assert_eq!(
            args(&["--id", "1", "--id", "2"]).required::<u32>("--id"),
            Err(CliError::Repeated("--id"))
        );
    }

    #[test]
    fn help_is_asked_for_anywhere() {
        assert!(args(&["--id", "1", "-h"]).wants_help());
        assert!(args(&["--help"]).wants_help());
        assert!(!args(&["--id", "1"]).wants_help());
    }

    #[test]
    fn missing_and_unreadable_values_are_named_with_what_was_expected() {
        assert_eq!(
            args(&["--id"]).required::<u32>("--id"),
            Err(CliError::NoValue("--id"))
        );
        assert_eq!(
            args(&[]).required::<u32>("--id"),
            Err(CliError::Missing("--id"))
        );
        let unreadable = args(&["--peer", "2@node2"]).required::<Peer>("--peer");
        assert_eq!(
            unreadable,
            Err(CliError::BadValue {
                option: "--peer",
                value: "2@node2".to_owned(),
                expected: Peer::EXPECTED,
            })
        );
        assert_eq!(
            unreadable.map_err(|error| error.to_string()),
            Err(
                "\"2@node2\" is not a value for --peer: expected <id>@<ipv4>[:<port>], with a \
                 unicast address and a port from 1 to 65535"
                    .to_owned()
            )
        );
    }

    #[test]
    fn models_are_named_as_on_the_command_line() {
        assert_eq!("rebot-arm".parse(), Ok(Model::RebotArm));
        assert_eq!("rpo".parse(), Ok(Model::Rpo));
        assert_eq!("arm".parse::<Model>(), Err(Unreadable(Model::EXPECTED)));
    }

    #[test]
    fn pose_is_three_finite_numbers() {
        for bad in ["1,2", "1,2,3,4", "1,2,x", "1,2,inf", ""] {
            assert_eq!(
                bad.parse::<Pose>(),
                Err(Unreadable(Pose::EXPECTED)),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn peer_port_defaults_to_the_state_port() {
        assert_eq!(
            "2@172.31.1.12".parse(),
            Ok(Peer {
                robot: 2,
                address: SocketAddrV4::new(Ipv4Addr::new(172, 31, 1, 12), 7400),
            })
        );
        assert_eq!(
            "10@127.0.0.1:7410".parse(),
            Ok(Peer {
                robot: 10,
                address: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 7410),
            })
        );
    }

    #[test]
    fn peer_is_refused_without_an_id_or_a_unicast_address_and_port() {
        for bad in [
            "172.31.1.12",
            "x@172.31.1.12",
            "2@node2",
            "2@1.2.3.4:port",
            "2@1.2.3.4:0",
            "2@0.0.0.0",
            "2@239.70.82.1",
            "2@255.255.255.255",
        ] {
            assert_eq!(
                bad.parse::<Peer>(),
                Err(Unreadable(Peer::EXPECTED)),
                "{bad:?}"
            );
        }
    }
}
