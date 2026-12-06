# Using the app from a phone

The Mac keeps doing the work. The phone shows every task and its agents,
follows an agent's terminal live, and, if you allow it, answers one: a line
of text, or the keys a question takes. What it may and may not do is in
`features.md`, §17.

The phone reaches the Mac over Tailscale, and only over Tailscale: the app
is plain HTTP, and Tailscale is what encrypts the way. On a home or café
Wi-Fi the app does not answer at all.

## Pair the phone

1. In the app, **Settings → Remote access**, switch on **Tailscale** (set up below).
   "Open on the phone" then lists this Mac's Tailscale address, like
   `http://100.101.102.103:7420`.
2. Open that address in the phone's browser.
3. In the app, choose **Pair a phone**. Type the six-digit code it shows
   on the phone. It works once, for two minutes.
4. On an iPhone: Share → **Add to Home Screen**, so it opens like an app.
5. To let the phone answer agents, switch on **Let phones type into
   agents**. Off, it only watches.

A phone you no longer use: **Forget** in the list. It is out at once.

**Keep the Mac awake.** Turn on the cup in the top bar. With Tailscale on,
it holds the Mac awake while any agent is running, not only while one is
working, so one waiting on you is still there to answer. Closing the lid
still sleeps the Mac; leave it open, or use it closed only on power with an
external display.

## Tailscale

The general way: no router settings, works behind any network.

1. Install Tailscale on the Mac (tailscale.com/download, or the Mac App
   Store) and sign in.
2. Install Tailscale on the phone and sign in to the same account.
3. In the app, switch on **Tailscale**, and pair as above.

The phone needs Tailscale connected whenever you use the app from it.
Tailscale's MagicDNS name for the Mac (`http://your-mac:7420`) works too.

## What to know

- **Plain HTTP.** Tailscale encrypts the way from the phone. That is why
  nothing else gets in: the app listens only on this Mac's Tailscale
  addresses, and turns away any other caller.
- **No Tailscale address?** Settings says "Needs Tailscale". The app looks
  for the address when you switch it on or start the app, so after starting
  Tailscale, switch it off and on.
- **macOS may ask** whether Layer may accept incoming connections
  the first time Tailscale is on. Allow it. The dev build asks for itself.
- **The port** is 7420 (the dev build's 7421). If something else holds
  it, Settings → Remote access says so.
- **Only agents take typing**, never shells, and only a line at a time:
  at most 512 bytes, as a terminal keeps.
