//! Built-in local loopback ANSI/Telnet Demo MUD server so users can immediately
//! explore WinTin26's ANSI colors, triggers, highlights, ticks, speedwalking,
//! and BPP Smart Client without needing an external internet connection.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::thread;
use wintin_core::telnet::{IAC, OPT_ECHO, WILL, WONT};

/// Spawn a lightweight local loopback MUD server on `127.0.0.1:0` and return its port.
pub fn spawn_demo_mud_server() -> std::io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();

    thread::Builder::new()
        .name("wintin26-demo-mud".to_string())
        .spawn(move || {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let Ok(mut writer) = stream.try_clone() else {
                return;
            };
            let reader = BufReader::new(stream);

            let welcome = concat!(
                "\x1b[1;36m============================================================\x1b[0m\r\n",
                "\x1b[1;33m        Welcome to the WinTin26 Local Demo Realm\x1b[0m\r\n",
                "\x1b[1;36m============================================================\x1b[0m\r\n",
                "\x1b[32mThe Silver Courtyard\x1b[0m\r\n",
                "Warm lantern light dances across carved obsidian flagstones.\r\n",
                "A crystalline fountain hums softly in the center of the plaza.\r\n",
                "\x1b[36m[Exits: \x1b[1;37mnorth east south west\x1b[0;36m]\x1b[0m\r\n",
                "\x1b[33mAn ancient bronze automaton stands ready for sparring.\x1b[0m\r\n",
                "\x1b[90mTry commands: look, score, who, fight, north, bpp, password, quit\x1b[0m\r\n",
                "\x1b[32m<100hp 80m 120mv>\x1b[0m "
            );
            let _ = writer.write_all(welcome.as_bytes());
            let _ = writer.flush();

            let mut hp: i32 = 100;
            let mut awaiting_pw = false;

            for line_res in reader.lines() {
                let Ok(raw_line) = line_res else {
                    break;
                };
                let cmd = raw_line.trim().to_ascii_lowercase();

                if awaiting_pw {
                    awaiting_pw = false;
                    let _ = writer.write_all(&[IAC, WONT, OPT_ECHO]);
                    let _ = writer.write_all(
                        b"\r\n\x1b[32mPassphrase verified (echo restored).\x1b[0m\r\n\x1b[32m<100hp 80m 120mv>\x1b[0m ",
                    );
                    let _ = writer.flush();
                    continue;
                }

                let response: String = match cmd.as_str() {
                    "" | "look" | "l" => format!(
                        "\x1b[1;32mThe Silver Courtyard\x1b[0m\r\n\
                         Cool night air drifts through tall basalt arches.\r\n\
                         \x1b[36m[Exits: \x1b[1;37mnorth east south west\x1b[0;36m]\x1b[0m\r\n\
                         \x1b[33mAn ancient bronze automaton stands ready.\x1b[0m\r\n\
                         \x1b[32m<{hp}hp 80m 120mv>\x1b[0m "
                    ),
                    "n" | "north" => format!(
                        "\x1b[1;34mHall of Starlight\x1b[0m\r\n\
                         Constellations shimmer across a vaulted sapphire dome.\r\n\
                         \x1b[36m[Exits: \x1b[1;37msouth\x1b[0;36m]\x1b[0m\r\n\
                         \x1b[32m<{hp}hp 80m 118mv>\x1b[0m "
                    ),
                    "s" | "south" => format!(
                        "\x1b[1;32mThe Silver Courtyard\x1b[0m\r\n\
                         You step back into the lantern-lit square.\r\n\
                         \x1b[36m[Exits: \x1b[1;37mnorth east south west\x1b[0;36m]\x1b[0m\r\n\
                         \x1b[32m<{hp}hp 80m 117mv>\x1b[0m "
                    ),
                    "e" | "east" => format!(
                        "\x1b[1;35mThe Alchemist's Conservatory\x1b[0m\r\n\
                         Copper alembics bubble with emerald and violet vapor.\r\n\
                         \x1b[36m[Exits: \x1b[1;37mwest\x1b[0;36m]\x1b[0m\r\n\
                         \x1b[32m<{hp}hp 80m 116mv>\x1b[0m "
                    ),
                    "w" | "west" => format!(
                        "\x1b[1;33mObsidian Armory\x1b[0m\r\n\
                         Racks of rune-etched blades gleam in crimson forge-light.\r\n\
                         \x1b[36m[Exits: \x1b[1;37meast\x1b[0;36m]\x1b[0m\r\n\
                         \x1b[32m<{hp}hp 80m 115mv>\x1b[0m "
                    ),
                    "score" => format!(
                        "\x1b[1;37m--- Character Sheet ---\x1b[0m\r\n\
                         Health : \x1b[32m{hp}/100\x1b[0m   Mana : \x1b[34m80/80\x1b[0m   Moves : \x1b[36m120/120\x1b[0m\r\n\
                         Gold   : \x1b[1;33m1,420\x1b[0m   XP   : \x1b[35m28,900\x1b[0m\r\n\
                         \x1b[32m<{hp}hp 80m 120mv>\x1b[0m "
                    ),
                    "who" => format!(
                        "\x1b[1;36m[ Players Online ]\x1b[0m\r\n\
                         [50 War] \x1b[1;37mValgar\x1b[0m the Implementor\r\n\
                         [42 Mag] \x1b[35mAurelia\x1b[0m Starweaver\r\n\
                         [35 Rog] \x1b[32mKaelen\x1b[0m Shadowstep\r\n\
                         \x1b[32m<{hp}hp 80m 120mv>\x1b[0m "
                    ),
                    "fight" | "kill automaton" => {
                        hp = (hp - 12).max(10);
                        format!(
                            "\x1b[1;31mThe bronze automaton hits you for 12 damage!\x1b[0m\r\n\
                             \x1b[1;32mYou counter-strike the automaton for 24 damage!\x1b[0m\r\n\
                             \x1b[32m<{hp}hp 80m 114mv>\x1b[0m "
                        )
                    }
                    "heal" | "cast heal" => {
                        hp = 100;
                        "\x1b[1;36mA warm silver aura restores your wounds!\x1b[0m\r\n\x1b[32m<100hp 65m 120mv>\x1b[0m ".to_string()
                    }
                    "password" => {
                        awaiting_pw = true;
                        let _ = writer.write_all(&[IAC, WILL, OPT_ECHO]);
                        let _ = writer.write_all(b"Enter vault password: ");
                        let _ = writer.flush();
                        continue;
                    }
                    "bpp" => concat!(
                        "BPP\r\nConfig\r\n2\r\nInventory\r\n3\r\nWear\r\nwear $1\r\nExamine\r\nexamine $1\r\nDrop\r\ndrop $1\r\n",
                        "Players\r\n2\r\nLook\r\nlook $1\r\nTell\r\ntell $1 hi!\r\nBPP\r\n",
                        "BPP\r\nContent\r\nInventory\r\n3\r\nDragon-Crested Helmet\r\nhelmet\r\n7\r\nIron Rations\r\nrations\r\n6\r\nScroll of Recall\r\nrecall\r\n6\r\nBPP\r\n",
                        "BPP\r\nContent\r\nPlayers\r\n2\r\nAurelia\r\nAurelia\r\n3\r\nKaelen\r\nKaelen\r\n3\r\nBPP\r\n",
                        "\x1b[36m[BPP Smart Client packets sent! Enable #bpp first to parse them.]\x1b[0m\r\n\x1b[32m<100hp 80m 120mv>\x1b[0m "
                    ).to_string(),
                    "quit" => {
                        let _ = writer.write_all(b"\x1b[33mFarewell, traveler!\x1b[0m\r\n");
                        let _ = writer.flush();
                        break;
                    }
                    other => format!(
                        "You say, '\x1b[1;37m{other}\x1b[0m'\r\n\x1b[32m<{hp}hp 80m 120mv>\x1b[0m "
                    ),
                };

                if writer.write_all(response.as_bytes()).is_err() {
                    break;
                }
                let _ = writer.flush();
            }
        })?;

    Ok(port)
}
