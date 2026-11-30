# NuclearSim

The Nuclear Game: a sandbox for nuclear physics with real nuclide data
(NUBASE2020): build nuclei, fission and fusion, decay chains, working
reactors (heavy-water, molten-salt, nuclear thermal rocket), fusion plasmas
and power plants, nuclear batteries and accelerator beams.

Physics, rendering and the panel GUI live in the shared
[SimCore](https://github.com/Plutonium239ohno/SimCore) library.

```
cargo run --release
```

Tab hides the panel, Space pauses, Z opens the magnifier; hover anything
for details.

## Tabs

- **Build** — tools in four groups (Matter, Structure, Reactor, Edit &
  measure): pick a group, then a tool; hover a tool for its key. Below it
  come its settings, with the full explanation under "How to use". Tools: walls (freehand, line, rectangle, circle, polygon;
  grid and angle snapping), nuclei, fill, spawners (feeds, or beams with an energy
  per nucleon, width, energy spread, divergence and pulses), pumps, drains,
  electric/magnetic field regions, control rods, fuel channels, neutron
  sources, the inspector and detectors, and Select: box-select walls,
  matter and parts (or any of the three), then copy, cut, paste, duplicate,
  drag to move, turn (90° or by the angle step), mirror, align to the grid
  or snap every point to it. The game pauses while you select or paste
  (and runs again afterwards if it was running); once a paste is placed,
  the previous tool comes back. Tools that place a nuclide show the
  nuclide picker right under them (picking one never switches tools).
  Fields can be a box, circle or ring, with B rising to the rim (a
  magnetic well or mirror) and an electric pull to the centre (a fusor).
  Wall materials include **generators** (steam turbine or thermoelectric
  heat engines, Carnot-limited), **photovoltaic/betavoltaic cells** (a band
  gap you set) and **scintillators** (gamma rays → light). **Heaters** heat
  a plasma's ions to a set temperature; **direct converters** bank the
  energy of charged products. The **Parts** tool places
  ready-made parts (fusion core, converter frame, lithium blanket, nuclear
  battery, rod bank, fuel lattice) and the blueprints you save from a
  selection (Select, Save as part). With **Inspect**, click any part to change it where it is:
  its settings open beside it; drag its corners to resize it, its middle
  to move it.
- **Controls** — everything you can adjust while it runs, in collapsible
  sections: every spawner and beam (nuclide or mix, rate, energy, direction,
  width, spread, pulses; an opposing beam in one click), every field region
  (B and E), control rods, fuel, neutron sources, pumps, and **Automation**
  (with an on/off switch): a controller that holds a reading (fission or
  fusion rate, power, decay heat, neutrons, temperature, period, a
  detector's rate) with the rods or by throttling the spawners, and rules —
  at a time, every so often, above/below a level, or at the first reaction
  of a kind → SCRAM, move the rods, throttle, fire a burst, set the
  sources, pause.
- **Reactions** — the results: reaction power (released, absorbed, net,
  beam power in, gain), decay heat, rates, the **power plant** (net
  electricity, Q = fusion ÷ heating, electricity from each kind of
  converter, photons lost), a **design checklist** (what's missing for it
  to work), graphs, the busiest reactions and
  their energy regime, the plant's state, drains, and what the scene is made
  of (fuel, bred fuel, fission products, poisons, fusion fuel and ash) with
  the decay heat of each, plus the spent-fuel pool.
- **Measure** — the inspector (a nucleus's properties, the reaction or decay
  that made it, its ancestry and what it became; follow it with the zoom)
  and detectors (box or line; everything, neutral, charged, positive,
  negative, one element or one isotope; energy spectrum), and the plasma's
  vital signs (ion temperature against the fuel's best, density, held
  energy, confinement time, self-heating).
- **Isotopes** — the chart of nuclides with what's in the scene lit up;
  click a square to choose it.
- **View**, **Scenes**, **Physics**, **Log** — colouring and overlays,
  scenarios and saved scenes, the physics settings (including the world
  edges: solid, or void so whatever leaves is gone), the event log.

## Keys

| Key | | Key | |
|---|---|---|---|
| 1–9 | tools | Space | pause |
| I | inspect | . | step |
| K | detector | [ / ] | speed |
| M | field region | Ctrl+Z / Ctrl+Y | undo / redo |
| F | push / pull | ↑ / ↓, X | rods, SCRAM |
| V, L, O | colour, trails, overlay | P | point nuclei |
| Z | magnifier | C | clear |
| G | grid snap | Ctrl (hold) | snap angles / squares |
| S | select | Ctrl+C / X / V / D | copy, cut, paste, duplicate |
| R / Shift+R | turn 90° right / left | Q / E | turn by the angle step |
| H / Shift+H | mirror ↔ / ↕ | Del, Esc | delete, cancel / deselect |
| H (no selection) | plasma heater | | |

## Photons

Gamma rays carry their energy: capture and fission gammas, the gamma lines
of known sources (Co-60, Cs-137, Na-22, Ir-192, Am-241...), 511 keV
annihilation photons, scintillation light. In matter they are absorbed
(photoelectric), scattered (Compton), turn into electron-positron pairs, or
split nuclei (photonuclear: D(γ,n)p, Be-9(γ,n), photofission), with
cross-sections that depend on the energy and the element; walls stop them
by thickness. Hover a photon to see its energy and wavelength; they're
drawn in their own colour.
