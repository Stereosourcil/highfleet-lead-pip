# Lead pip for the 180 mm guns

A mod for **HighFleet** (Steam version 1.163) that shows you where to aim your 180 mm guns to hit a moving ship.

![The lead pip in combat](docs/lead_pip.gif)

*The diamond turns green, the shells go out, and they land. The box in the corner is a close-up of my ship, added for this GIF.*

## Why I made it

Hardly anyone uses the 180 mm guns at the moment. They hit hard, but they're only worth it if you don't miss, and missing is easy when the target keeps moving while your shell is on its way. So most players go for the Molot instead, and I get why.

I think the 180 mm deserves better than that. With a bit of help on the aim, each shot has a much better chance of counting, and I hope it gets more people to put one on their ships.

## How it works

When your ship carries a working 180 mm gun, a small diamond appears around it, just outside the aim arrow. Turn the arrow onto the diamond and fire.

- **White and hollow:** keep turning towards it.
- **Green with a dot:** you're on target, fire.
- **Faint:** the shell would disappear before getting there. This mostly happens with armour-piercing shells, which only last one second.

It follows the ship you have locked, or the nearest enemy if you haven't locked one.

The mod takes into account the target's speed, your own speed, gravity, air drag and the type of shell you have loaded. It can't guess that the target is about to turn, though, and the game gives every shell a slightly random speed and some spread. It's a good aim, not a guaranteed hit. Laser-guided shells are treated like ordinary ones.

## Installation

You need [logdot's Highfleet-Modloader](https://github.com/logdot/Highfleet-Modloader) (v4).

Download the ZIP from the [latest release](https://github.com/Stereosourcil/highfleet-lead-pip/releases/latest) and extract it into the `Modloader` folder of your game. The DLL goes into `mods` and the settings into `config`.

## Settings

They are in `Modloader/config/hf_lead_pip.json`, which the game reads each time it starts.

| Key | Default | What it does |
|---|---|---|
| `enabled` | `true` | Turns the mod on or off |
| `calibre_keys` | `[25]` | Guns that get the pip: 15 = 100 mm, 20 = 130 mm, 25 = 180 mm |
| `radius_px` | `112` | Distance from your ship, in pixels (the aim arrow is at 100) |
| `size` | `1.25` | Size of the diamond |
| `opacity` | `0.9` | Opacity of the diamond |
| `colour` | `"ffffff"` | Normal colour (RRGGBB) |
| `colour_ready` | `"40ff60"` | Colour when you're on target |

## Credits

Thanks to logdot for the modloader and the mod API. The code is under the MIT licence.
