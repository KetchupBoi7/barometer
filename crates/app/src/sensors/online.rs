//! Wi-Fi, the connection to the internet, and what answers over a network.
//! Everything here can take a while, so it runs as a job.

use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::time::{Duration, Instant};

use windows::Networking::Connectivity::{
    DataUsageGranularity, NetworkConnectivityLevel, NetworkInformation, NetworkUsageStates,
    TriStates,
};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::NetworkManagement::IpHelper::{
    IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY,
};
use windows::Win32::Networking::NetworkListManager::{INetworkListManager, NetworkListManager};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime};
use windows::Win32::System::Time::{SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime};

use barometer_core::explain::Missing;
use barometer_core::metrics::GIB;
use barometer_core::reading::{Kind, Value};
use barometer_core::remote::Remote;

use super::network;
use crate::{http, json};

pub type Answer = Result<Value, Missing>;

pub fn wifi() -> Answer {
    if !network::adapters().iter().any(network::Adapter::is_wifi) {
        return Err(Missing::NoHardware("Wi-Fi"));
    }
    let profiles = NetworkInformation::GetConnectionProfiles();
    let connected = profiles.ok().and_then(|profiles| {
        profiles.into_iter().find(|profile| {
            let level = profile.GetNetworkConnectivityLevel();
            profile.IsWlanConnectionProfile() == Ok(true)
                && level.is_ok_and(|level| level != NetworkConnectivityLevel::None)
        })
    });
    let profile = connected.ok_or(Missing::Idle("Wi-Fi isn't connected."))?;
    let bars = profile.GetSignalBars().and_then(|bars| bars.Value());
    let bars = bars.map_err(|_| Missing::NotReported)?;
    let name = profile.ProfileName().unwrap_or_default();
    Ok(Value::number(f64::from(bars) * 20.0).named(name.to_string_lossy()))
}

pub fn online() -> Answer {
    let online = unsafe {
        CoCreateInstance::<_, INetworkListManager>(&NetworkListManager, None, CLSCTX_ALL)
            .and_then(|list| list.IsConnectedToInternet())
    };
    match online {
        Ok(online) => Ok(Value::flag(online.as_bool())),
        Err(error) => Err(Missing::Failed(error.message())),
    }
}

/// Since the first of this month, over every connection.
pub fn data_used() -> Answer {
    let failed = |error: windows::core::Error| Missing::Failed(error.message());
    let ticks =
        |time: FILETIME| (i64::from(time.dwHighDateTime) << 32) | i64::from(time.dwLowDateTime);
    let time = |ticks| windows::Foundation::DateTime {
        universal_time: ticks,
    };
    let (mut start, mut universal) = (FILETIME::default(), SYSTEMTIME::default());
    unsafe {
        let now = GetLocalTime();
        let first = SYSTEMTIME {
            wYear: now.wYear,
            wMonth: now.wMonth,
            wDay: 1,
            ..Default::default()
        };
        TzSpecificLocalTimeToSystemTime(None, &first, &mut universal).map_err(failed)?;
        SystemTimeToFileTime(&universal, &mut start).map_err(failed)?;
    }
    let now = ticks(unsafe { GetSystemTimeAsFileTime() });
    let every = NetworkUsageStates {
        Roaming: TriStates::DoNotCare,
        Shared: TriStates::DoNotCare,
    };
    let mut bytes = 0;
    for profile in NetworkInformation::GetConnectionProfiles().map_err(failed)? {
        let usage = profile
            .GetNetworkUsageAsync(
                time(ticks(start)),
                time(now),
                DataUsageGranularity::Total,
                every,
            )
            .and_then(|usage| usage.join());
        for part in usage.into_iter().flatten() {
            bytes += part.BytesReceived().unwrap_or(0) + part.BytesSent().unwrap_or(0);
        }
    }
    Ok(Value::number(bytes as f64 / GIB))
}

/// Asks a host for an echo again and again.
pub fn ping(host: String) -> impl FnMut() -> Answer {
    const LOOK_AGAIN: Duration = Duration::from_secs(300);
    let mut address: Option<(Ipv4Addr, Instant)> = None;
    move || {
        if host.is_empty() {
            return Err(Missing::NotSet("an address to ping"));
        }
        if address.is_none_or(|(_, since)| since.elapsed() > LOOK_AGAIN) {
            address = look_up(&host).map(|found| (found, Instant::now()));
        }
        let (found, _) = address.ok_or(Missing::Idle("Nobody knows that address."))?;
        let answer = echo(found).ok_or(Missing::Idle("No answer."));
        if answer.is_err() {
            address = None;
        }
        answer.map(|ms| Value::number(ms).named(&host))
    }
}

fn look_up(host: &str) -> Option<Ipv4Addr> {
    let found = (host, 0).to_socket_addrs().ok()?;
    found.into_iter().find_map(|address| match address {
        SocketAddr::V4(address) => Some(*address.ip()),
        SocketAddr::V6(_) => None,
    })
}

/// How long the way there and back takes, in milliseconds.
fn echo(address: Ipv4Addr) -> Option<f64> {
    const DATA: &[u8; 32] = b"abcdefghijklmnopqrstuvwabcdefghi";
    const PATIENCE_MS: u32 = 2000;
    let mut reply = [0u64; 32];
    unsafe {
        let handle = IcmpCreateFile().ok()?;
        let count = IcmpSendEcho(
            handle,
            u32::from_ne_bytes(address.octets()),
            DATA.as_ptr().cast(),
            DATA.len() as u16,
            None,
            reply.as_mut_ptr().cast(),
            size_of_val(&reply) as u32,
            PATIENCE_MS,
        );
        let _ = IcmpCloseHandle(handle);
        let reply = &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>();
        (count > 0 && reply.Status == 0).then_some(f64::from(reply.RoundTripTime))
    }
}

/// A reading of barometer on another PC.
pub fn other_pc(source: &str) -> impl FnMut() -> Answer {
    let remote = source.parse::<Remote>();
    move || {
        let Ok(remote) = &remote else {
            return Err(Missing::NotSet("the other PC's address"));
        };
        let body =
            http::fetch_near(&remote.url()).ok_or(Missing::Idle("The other PC doesn't answer."))?;
        let reading = json::object(&body)
            .and_then(|all| json::inside(&all, "readings"))
            .and_then(|readings| json::inside(&readings, &remote.slot.to_string()))
            .ok_or(Missing::Idle("The other PC doesn't share that reading."))?;
        let number = json::number(&reading, "number");
        let number = number.ok_or(Missing::Idle("The other PC has no value for it now."))?;
        Ok(Value {
            number,
            text: json::text(&reading, "text").unwrap_or_default(),
            kind: json::text(&reading, "kind").and_then(|kind| Kind::from_key(&kind)),
            unit: json::text(&reading, "unit").unwrap_or_default(),
            ..Value::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pc_answers_itself() {
        let mut local = ping("127.0.0.1".into());
        assert!(local().unwrap().number < 100.0);
        assert_eq!(
            ping(String::new())(),
            Err(Missing::NotSet("an address to ping"))
        );
        assert!(other_pc("no address")().is_err());
    }
}
