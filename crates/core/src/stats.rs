use std::collections::HashMap;
use std::time::Duration;

use crate::session::Connection;

const LINUX: &str = "echo @stat; head -n 1 /proc/stat 2>/dev/null; \
echo @mem; grep -E '^(MemTotal|MemAvailable):' /proc/meminfo 2>/dev/null; \
echo @net; cat /proc/net/dev 2>/dev/null; \
echo @up; cat /proc/uptime 2>/dev/null";

const BSD: &str = "echo @cp; sysctl -n kern.cp_time 2>/dev/null; \
echo @mem; sysctl -n hw.pagesize hw.physmem vm.stats.vm.v_free_count vm.stats.vm.v_inactive_count 2>/dev/null; \
echo @boot; sysctl -n kern.boottime 2>/dev/null; \
echo @now; date +%s; \
echo @ifs; netstat -ibn 2>/dev/null";

const MAC: &str = "echo @pcpu; ps -A -o %cpu= 2>/dev/null | awk '{s+=$1} END {print s}'; \
echo @ncpu; sysctl -n hw.ncpu 2>/dev/null; \
echo @memsize; sysctl -n hw.memsize 2>/dev/null; \
echo @vm; vm_stat 2>/dev/null; \
echo @boot; sysctl -n kern.boottime 2>/dev/null; \
echo @now; date +%s; \
echo @ifs; netstat -ibn 2>/dev/null";

const DISK: &str = "; echo @disk; df -Pk / 2>/dev/null | tail -n 1";

const SKIP_NET: &[&str] = &["lo", "veth", "docker", "br-"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Os {
    Linux,
    Bsd,
    Mac,
}

impl Os {
    pub fn from_uname(out: &str) -> Option<Self> {
        match out.lines().next()?.trim() {
            "Linux" => Some(Self::Linux),
            "Darwin" => Some(Self::Mac),
            "FreeBSD" | "OpenBSD" | "NetBSD" | "DragonFly" => Some(Self::Bsd),
            _ => None,
        }
    }

    fn command(self) -> &'static str {
        match self {
            Self::Linux => LINUX,
            Self::Bsd => BSD,
            Self::Mac => MAC,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Cpu {
    Ticks(u64, u64),
    Percent(f32),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sample {
    cpu: Option<Cpu>,
    mem: Option<(u64, u64)>,
    disk: Option<(u64, u64)>,
    net: Option<(u64, u64)>,
    uptime: Option<Duration>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stats {
    pub cpu: Option<f32>,
    pub mem: Option<(u64, u64)>,
    pub disk: Option<(u64, u64)>,
    pub net: Option<(u64, u64)>,
    pub uptime: Option<Duration>,
}

async fn run(conn: &Connection, command: &str) -> Option<String> {
    let out = tokio::time::timeout(Duration::from_secs(5), conn.exec(command))
        .await
        .ok()?
        .ok()?;
    Some(out.stdout_str())
}

pub async fn detect(conn: &Connection) -> Option<Os> {
    Os::from_uname(&run(conn, "uname -s").await?)
}

pub async fn sample(conn: &Connection, os: Os, disk: bool) -> Option<Sample> {
    let command = if disk {
        format!("{}{DISK}", os.command())
    } else {
        os.command().to_string()
    };
    parse(os, &run(conn, &command).await?)
}

fn numbers(s: &str) -> Vec<u64> {
    s.split(|c: char| c.is_whitespace() || c == ',')
        .filter_map(|x| x.parse().ok())
        .collect()
}

fn sections(out: &str) -> HashMap<&str, Vec<&str>> {
    let mut map: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut section = "";
    for line in out.lines() {
        if let Some(name) = line.strip_prefix('@') {
            section = name.trim();
            map.entry(section).or_default();
        } else {
            map.entry(section).or_default().push(line);
        }
    }
    map
}

fn first_number<T: std::str::FromStr>(lines: Option<&Vec<&str>>) -> Option<T> {
    lines?.first()?.split_whitespace().next()?.parse().ok()
}

pub fn parse(os: Os, out: &str) -> Option<Sample> {
    let parts = sections(out);
    let part = |name: &str| parts.get(name);
    let mut s = match os {
        Os::Linux => linux(part("stat"), part("mem"), part("net"), part("up")),
        Os::Bsd => Sample {
            cpu: part("cp").and_then(|l| ticks(&numbers(l.first()?))),
            mem: part("mem").and_then(|l| bsd_memory(l)),
            net: part("ifs").and_then(|l| bsd_net(l)),
            uptime: boot_uptime(part("boot"), part("now")),
            ..Sample::default()
        },
        Os::Mac => Sample {
            cpu: mac_cpu(part("pcpu"), part("ncpu")),
            mem: first_number(part("memsize"))
                .zip(part("vm"))
                .and_then(|(total, vm)| mac_memory(total, vm)),
            net: part("ifs").and_then(|l| bsd_net(l)),
            uptime: boot_uptime(part("boot"), part("now")),
            ..Sample::default()
        },
    };
    s.disk = part("disk").and_then(|l| disk(l.first()?));
    (s.cpu.is_some() || s.mem.is_some()).then_some(s)
}

fn ticks(v: &[u64]) -> Option<Cpu> {
    let idle = *v.last()?;
    (v.len() >= 4).then_some(())?;
    let total = v.iter().fold(0u64, |a, &b| a.saturating_add(b));
    Some(Cpu::Ticks(total.saturating_sub(idle), total))
}

fn linux(
    stat: Option<&Vec<&str>>,
    mem: Option<&Vec<&str>>,
    net: Option<&Vec<&str>>,
    up: Option<&Vec<&str>>,
) -> Sample {
    let cpu = stat
        .and_then(|l| l.iter().find_map(|line| line.strip_prefix("cpu ")))
        .and_then(|rest| {
            let v = numbers(rest);
            let idle = v.get(3)?.saturating_add(v.get(4).copied().unwrap_or(0));
            (v.len() >= 4).then_some(())?;
            let total = v.iter().take(8).fold(0u64, |a, &b| a.saturating_add(b));
            Some(Cpu::Ticks(total.saturating_sub(idle), total))
        });
    let kb = |key: &str| {
        mem?.iter()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|rest| numbers(rest).first().map(|n| n.saturating_mul(1024)))
    };
    let mem = kb("MemTotal:")
        .zip(kb("MemAvailable:"))
        .map(|(total, free)| (total.saturating_sub(free), total));
    let net = net.and_then(|lines| {
        lines
            .iter()
            .filter_map(|line| {
                let (name, rest) = line.split_once(':')?;
                if SKIP_NET.iter().any(|p| name.trim().starts_with(p)) {
                    return None;
                }
                match numbers(rest).get(..9)? {
                    &[rx, .., tx] => Some((rx, tx)),
                    _ => None,
                }
            })
            .reduce(|(r, t), (rx, tx)| (r.saturating_add(rx), t.saturating_add(tx)))
    });
    let uptime = up
        .and_then(|l| l.first()?.split_whitespace().next()?.parse::<f64>().ok())
        .filter(|x| x.is_finite() && (0. ..1e12).contains(x))
        .map(Duration::from_secs_f64);
    Sample {
        cpu,
        mem,
        net,
        uptime,
        ..Sample::default()
    }
}

fn bsd_memory(lines: &[&str]) -> Option<(u64, u64)> {
    let v: Vec<u64> = lines.iter().flat_map(|l| numbers(l)).collect();
    let &[page, total, free, inactive] = v.as_slice() else {
        return None;
    };
    let avail = free.saturating_add(inactive).saturating_mul(page);
    Some((total.saturating_sub(avail), total))
}

fn mac_memory(total: u64, vm: &[&str]) -> Option<(u64, u64)> {
    let page = vm
        .first()?
        .split("page size of")
        .nth(1)
        .and_then(|rest| numbers(rest).first().copied())?;
    let pages = |key: &str| {
        vm.iter()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|rest| rest.trim().trim_end_matches('.').parse::<u64>().ok())
    };
    let avail = ["Pages free:", "Pages inactive:", "Pages speculative:"]
        .iter()
        .map(|k| pages(k))
        .sum::<Option<u64>>()?
        .saturating_mul(page);
    Some((total.saturating_sub(avail), total))
}

fn mac_cpu(pcpu: Option<&Vec<&str>>, ncpu: Option<&Vec<&str>>) -> Option<Cpu> {
    let sum: f32 = first_number(pcpu)?;
    let n: u32 = first_number(ncpu).filter(|&n| n > 0)?;
    sum.is_finite()
        .then(|| Cpu::Percent((sum / n as f32).clamp(0., 100.)))
}

fn bsd_net(lines: &[&str]) -> Option<(u64, u64)> {
    lines
        .iter()
        .filter(|l| l.contains("<Link#"))
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let name = f.first()?;
            if SKIP_NET.iter().any(|p| name.starts_with(p)) {
                return None;
            }
            let n = f.len();
            let rx = f.get(n.checked_sub(5)?)?.parse::<u64>().ok()?;
            let tx = f.get(n - 2)?.parse::<u64>().ok()?;
            Some((rx, tx))
        })
        .reduce(|(r, t), (rx, tx)| (r.saturating_add(rx), t.saturating_add(tx)))
}

fn boot_uptime(boot: Option<&Vec<&str>>, now: Option<&Vec<&str>>) -> Option<Duration> {
    let line = boot?.first()?;
    let boot = match line.split_once("sec =") {
        Some((_, rest)) => numbers(rest.trim_start().split(',').next()?)
            .first()
            .copied()?,
        None => numbers(line).first().copied()?,
    };
    let now: u64 = first_number(now)?;
    now.checked_sub(boot).map(Duration::from_secs)
}

fn disk(line: &str) -> Option<(u64, u64)> {
    let f: Vec<&str> = line.split_whitespace().collect();
    let total = f.get(1)?.parse::<u64>().ok()?;
    let used = f.get(2)?.parse::<u64>().ok()?;
    Some((used.saturating_mul(1024), total.saturating_mul(1024)))
}

impl Sample {
    pub fn has_disk(&self) -> bool {
        self.disk.is_some()
    }

    pub fn keep_disk(mut self, prev: Option<&Sample>) -> Self {
        self.disk = self.disk.or(prev.and_then(|p| p.disk));
        self
    }

    pub fn stats(&self, prev: Option<&Sample>, elapsed: Duration) -> Stats {
        let secs = elapsed.as_secs_f64();
        let cpu = match (prev.and_then(|p| p.cpu), self.cpu) {
            (_, Some(Cpu::Percent(p))) => Some(p),
            (Some(Cpu::Ticks(b0, t0)), Some(Cpu::Ticks(b1, t1))) => t1
                .checked_sub(t0)
                .filter(|&d| d > 0)
                .map(|dt| (b1.saturating_sub(b0) as f64 / dt as f64 * 100.).min(100.) as f32),
            _ => None,
        };
        let net = prev
            .and_then(|p| p.net)
            .zip(self.net)
            .filter(|_| secs > 0.)
            .and_then(|((r0, t0), (r1, t1))| {
                let rate = |a: u64, b: u64| b.checked_sub(a).map(|d| (d as f64 / secs) as u64);
                rate(r0, r1).zip(rate(t0, t1))
            });
        Stats {
            cpu,
            mem: self.mem,
            disk: self.disk,
            net,
            uptime: self.uptime,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "@stat
cpu  1000 0 500 8000 500 0 0 0 0 0
@mem
MemTotal:        4000000 kB
MemAvailable:    3000000 kB
@net
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 9999999 100 0 0 0 0 0 0 9999999 100 0 0 0 0 0 0
  eth0: 1000000 900 0 0 0 0 0 0 200000 500 0 0 0 0 0 0
  eth1: 1000 9 0 0 0 0 0 0 500 5 0 0 0 0 0 0
docker0: 9999 1 0 0 0 0 0 0 9999 1 0 0 0 0 0 0
vethab12: 9999 1 0 0 0 0 0 0 9999 1 0 0 0 0 0 0
@disk
/dev/sda1 51475068 20768848 28068396 43% /
@up
266420.53 1048093.95
";

    const SECOND: &str = "@stat
cpu  1300 0 600 8500 600 0 0 0 0 0
@mem
MemTotal:        4000000 kB
MemAvailable:    2000000 kB
@net
    lo: 99999999 100 0 0 0 0 0 0 99999999 100 0 0 0 0 0 0
  eth0: 4000000 900 0 0 0 0 0 0 800000 500 0 0 0 0 0 0
  eth1: 1000 9 0 0 0 0 0 0 500 5 0 0 0 0 0 0
@disk
/dev/sda1 51475068 20768848 28068396 43% /
@up
266423.53 1048093.95
";

    #[test]
    fn reads_linux_proc() {
        let s = parse(Os::Linux, FIRST).expect("linux output");
        assert_eq!(s.cpu, Some(Cpu::Ticks(1500, 10000)));
        assert_eq!(s.mem, Some((1_024_000_000, 4_096_000_000)));
        assert_eq!(s.net, Some((1_001_000, 200_500)));
        assert_eq!(s.disk, Some((20768848 * 1024, 51475068 * 1024)));
        assert_eq!(s.uptime.map(|d| d.as_secs()), Some(266420));
    }

    #[test]
    fn rates_need_two_samples() {
        let a = parse(Os::Linux, FIRST).expect("linux output");
        let b = parse(Os::Linux, SECOND).expect("linux output");
        let first = a.stats(None, Duration::ZERO);
        assert_eq!(first.cpu, None);
        assert_eq!(first.net, None);
        assert_eq!(first.mem, a.mem);
        let st = b.stats(Some(&a), Duration::from_secs(3));
        assert_eq!(st.cpu, Some(40.));
        assert_eq!(st.net, Some((1_000_000, 200_000)));
        assert_eq!(st.mem, Some((2_048_000_000, 4_096_000_000)));
        let back = a.stats(Some(&b), Duration::from_secs(3));
        assert_eq!((back.cpu, back.net), (None, None));
    }

    #[test]
    fn disk_is_kept_from_the_last_reading() {
        let a = parse(Os::Linux, FIRST).expect("linux output");
        let b = parse(Os::Linux, "@stat\ncpu 1 2 3 4\n").expect("cpu");
        assert!(!b.has_disk());
        assert_eq!(b.clone().keep_disk(None).disk, None);
        let kept = b.keep_disk(Some(&a));
        assert_eq!(kept.disk, a.disk);
    }

    const MAC: &str = "@pcpu
221.7
@ncpu
10
@memsize
17179869184
@vm
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                                     9011.
Pages active:                                 309519.
Pages inactive:                               308408.
Pages speculative:                               890.
Pages throttled:                                   0.
Pages wired down:                             204118.
\"Translation faults\":                     4030933829.
@boot
{ sec = 1795458681, usec = 401794 } Mon Nov 23 19:31:21 2026
@now
1795975960
@ifs
Name       Mtu   Network       Address            Ipkts Ierrs     Ibytes    Opkts Oerrs     Obytes  Coll
lo0        16384 <Link#1>                       1249922     0  464809474  1249922     0  464809474     0
lo0        16384 127           127.0.0.1        1249922     -  464809474  1249922     -  464809474     -
gif0*      1280  <Link#2>                             0     0          0        0     0          0     0
en0        1500  <Link#11>   02:00:00:00:00:01  9000000     0 7000000000  4000000     0  600000000     0
en0        1500  192.168.1     192.168.1.20     9000000     - 7000000000  4000000     -  600000000     -
@disk
/dev/disk3s1s1   482746452  13487644   9782464    58%    /
";

    const FREEBSD: &str = "@cp
1200 30 800 70 7900
@mem
4096
8531951616
1000000
500000
@boot
{ sec = 1700000000, usec = 25000 } Tue Nov 14 22:13:20 2023
@now
1700090000
@ifs
Name    Mtu Network       Address              Ipkts Ierrs Idrop     Ibytes    Opkts Oerrs     Obytes  Coll
em0    1500 <Link#1>      02:00:00:00:00:02   123456     0     0   98765432    65432     0    1234567     0
em0       - 10.0.2.0/24   10.0.2.15           120000     -     -   90000000    60000     -    1000000     -
lo0   16384 <Link#2>      lo0                     10     0     0       1000       10     0       1000     0
@disk
/dev/ada0p2    30450396  9876543  18137822    35%    /
";

    #[test]
    fn tells_systems_apart() {
        assert_eq!(Os::from_uname("Linux\n"), Some(Os::Linux));
        assert_eq!(Os::from_uname("Darwin\n"), Some(Os::Mac));
        assert_eq!(Os::from_uname("FreeBSD\n"), Some(Os::Bsd));
        assert_eq!(Os::from_uname("OpenBSD"), Some(Os::Bsd));
        assert_eq!(Os::from_uname("MINGW64_NT-10.0"), None);
        assert_eq!(Os::from_uname(""), None);
    }

    #[test]
    fn reads_a_mac() {
        let s = parse(Os::Mac, MAC).expect("mac output");
        assert_eq!(s.cpu, Some(Cpu::Percent(22.17)));
        let free = (9011 + 308408 + 890) * 16384;
        assert_eq!(s.mem, Some((17179869184 - free, 17179869184)));
        assert_eq!(s.net, Some((7000000000, 600000000)));
        assert_eq!(s.uptime, Some(Duration::from_secs(1795975960 - 1795458681)));
        assert_eq!(s.disk, Some((13487644 * 1024, 482746452 * 1024)));
        assert_eq!(s.stats(None, Duration::ZERO).cpu, Some(22.17));
    }

    #[test]
    fn reads_freebsd() {
        let a = parse(Os::Bsd, FREEBSD).expect("freebsd output");
        assert_eq!(a.cpu, Some(Cpu::Ticks(2100, 10000)));
        let free = (1000000 + 500000) * 4096;
        assert_eq!(a.mem, Some((8531951616 - free, 8531951616)));
        assert_eq!(a.net, Some((98765432, 1234567)));
        assert_eq!(a.uptime, Some(Duration::from_secs(90000)));
        assert_eq!(a.disk, Some((9876543 * 1024, 30450396 * 1024)));
        let b = parse(
            Os::Bsd,
            &FREEBSD.replace("1200 30 800 70 7900", "1500 30 800 70 8500"),
        )
        .expect("freebsd output");
        let cpu = b.stats(Some(&a), Duration::from_secs(1)).cpu.expect("cpu");
        assert_eq!(cpu.round(), 33.);
        let open = parse(
            Os::Bsd,
            "@cp\n100,0,50,0,10,840\n@boot\n1700000000\n@now\n1700000100\n",
        )
        .expect("openbsd output");
        assert_eq!(open.cpu, Some(Cpu::Ticks(160, 1000)));
        assert_eq!(open.mem, None);
        assert_eq!(open.uptime, Some(Duration::from_secs(100)));
    }

    #[test]
    fn other_systems_give_nothing() {
        assert_eq!(parse(Os::Mac, ""), None);
        assert_eq!(parse(Os::Bsd, FIRST), None);
        assert_eq!(parse(Os::Mac, "@pcpu\nnan\n@ncpu\n0\n@memsize\nx\n"), None);
        assert_eq!(parse(Os::Linux, ""), None);
        assert_eq!(
            parse(
                Os::Linux,
                "@stat\n@mem\n@net\n@disk\n/dev/disk1s1 100 50 50 50% /\n@up\n"
            ),
            None
        );
        assert_eq!(parse(Os::Linux, "This account is restricted\n"), None);
        assert_eq!(
            parse(Os::Linux, "@stat\ncpu a b c d\n@mem\nMemTotal: x kB\n"),
            None
        );
        assert_eq!(
            parse(Os::Linux, "@stat\ncpu 1 2 3 4\n@mem\nMemTotal: 18446744073709551615 kB\n@disk\nx 18446744073709551615 18446744073709551615\n@up\n1e300\n")
                .map(|s| (s.mem, s.uptime)),
            Some((None, None))
        );
    }
}
