# Your computers

Reach each of your computers from the others, wherever they are. You open nothing in a router or firewall. The connection goes through your Zack server, which cannot read it.

## Add one

1. On a computer that is connected to Zack, run:

   ```sh
   zack computer add
   ```

2. Paste the line it prints into a terminal on the other computer. It works once, for 15 minutes.
3. Both show a number. If it is the same, press Enter on both. The new one also asks whether your agents may work there.

Does the new computer need to work before anyone unlocks its keyring? Set `ZACK_CREDENTIAL_STORE=file` in the environment of the terminal there before pasting the line. With `zack computer add <host>` over SSH, set it for that command on the first computer. This explicitly allows the new computer to keep its sign-in in a private plaintext file.

From then on:

```sh
ssh web-2.zack
```

## Let an agent work there

Agents may not use another computer until you allow it there: `zack computer agents on`. Then an agent runs commands with

```sh
zack on web-2 -- <command>
```

Zack also brings an agent of its own, [Pi](https://github.com/earendil-works/pi), unchanged except for its name. `zack agent` opens it in the folder you are in. The first time, it downloads itself (about 60 MB). Type `/login` and choose who does the thinking, for example OpenAI with your ChatGPT plan. That sign-in stays on this computer.

`zack agent --on web-2` keeps the agent here and does its work over there, for one hour, or up to eight with `--hours 8`. With `--look` it can only read there. When the time is over or you leave, everything it started there ends, and Zack says whether something is left.

## Who gets where

Only your own computers are in the list, never those of a colleague. A new one does not reach your others, unless you press `b` instead of Enter or run `zack computer allow <name>` on the one it should reach.

Whoever comes in runs as the user who pasted the line. If you paste it as root, that is root.

## Stop

| | |
| --- | --- |
| `zack computer list` | All of them, and who is on this one now |
| `zack computer agents off` | No agents here any more |
| `zack computer close` | Nobody gets in here. Only somebody at this computer can open it again, with `zack computer open` |
| `zack computer remove <name>` | For a lost one. Also under **Access**, on the phone too. At `/access` on your server, a tick also signs out everything else of yours on it |

A computer that is off closes when it is online again. The list says "asked to close" until then.

`scp` needs `sftp-server` on the other side. After a restart, a Mac or a Windows computer is reachable once somebody has signed in.

[What can go wrong, and what answers it](ROAD.md)
