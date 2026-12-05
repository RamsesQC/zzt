# Work history and feature decisions

This note consolidates the work, decisions, and follow-up ideas discussed for
this project through 5 December 2026. It is a working history rather than a
replacement for the detailed design documents:

- [Project-local OSM snapshots](./PROJECT_OSM_SNAPSHOTS.md)
- [Curated built-in areas](./BUILT_IN_AREAS.md)
- [Incremental implementation plan](./IMPLEMENTATION_PLAN.md)
- [Feature specifications](./Specs.md)

## Completed work

### OSM data and custom-area reliability

- Investigated whether repeated driving-road edits or saved geometry had a
  hard limit. No explicit road-toggle limit was found; the reported slowdown
  was associated with interaction/render work rather than a capture cap.
- Fixed a UI lockup when excluding roads at neighbourhood entry points. Roads
  excluded from the driving graph remain visible; rendering now handles entry
  points that no longer have a reachable cell color.
- Clarified that “Autosave failed” is shown as a browser alert. Project edits
  are autosaved as project data; the underlying OSM snapshot is separate.
- Added local OSM snapshot storage in IndexedDB for custom projects. A
  successful first import is cached, and reopening the same project uses the
  cached data instead of making another Overpass request.
- Improved Overpass imports with response validation, bounded retries,
  timeouts, clearer errors, and failover from the primary public endpoint to a
  secondary endpoint. The import flow retains a failed drawn area so it can be
  retried without redrawing.
- Added project-deletion cleanup for the corresponding IndexedDB OSM snapshot.
  If snapshot cleanup fails, the project deletion still completes and the user
  is warned that cached bytes may remain.
- Documented how custom snapshots differ from curated built-ins. Built-ins
  use published assets; custom snapshots are local to the browser profile.
  The suggested Montreal built-in was discussed but was not added.

### Driving-graph eligibility and road editing

- Added the ability to exclude an existing road from driving routes while
  keeping its geometry visible on the map.
- Kept driving-graph eligibility distinct from modal filters, which restrict
  movement at a point or along a road.
- The eligibility setting is saved with project edits and named
  configurations. The UI-lock fix above protects rendering when exclusions
  affect neighbourhood entry points.

### Impact on one destination

- Added inbound destination analysis alongside outbound analysis, respecting
  one-way streets and directed routes.
- Added the `R` shortcut. In **Outbound / Inbound** mode it switches the
  displayed direction. In **Both** mode it changes which direction's route
  layers are on top; the active top direction is identified in the statistics.
- Added the **Outbound / Inbound** and **Both** analysis modes. Both mode
  averages the two complete directional time ratios for the map gradient.
  Incomplete directional comparisons are not included in that mean.
- Added direction-specific route colors, restored marker and route rendering
  by registering the route layers in map z-order, and prevented road clicks
  from unexpectedly switching to Route mode.
- Added signed distance and time changes (`after - before`) for outbound and
  inbound comparisons. Both mode also shows the average signed distance and
  time changes when both directional comparisons are complete; otherwise the
  average is unavailable.
- Explained that OSM `maxspeed` is used when parseable, with road-class speed
  defaults as fallback. The main-road slowdown factor influences route choice;
  it does not directly change the base speed used to report travel time.

### Saved configuration management

- Added named snapshots of the editable project state, kept separate from the
  original OSM baseline. Restoring a snapshot replaces the active edits and
  asks for confirmation.
- Added configuration rename, quick save (overwrite the selected snapshot),
  and delete (with confirmation). Duplicate names are rejected.
- The editor records which saved configuration was last restored and shows it
  as the **Active configuration**, independently of the currently selected
  configuration. This identity persists through autosaves/reloads, follows a
  rename, and is cleared if that configuration is deleted.
- The active marker represents the last explicitly restored saved
  configuration; it is not a continuous comparison of current edits against
  the snapshot. Further edits do not clear the marker.

## Decisions and behavior to preserve

- Keep the original OSM baseline separate from saved configurations and from
  the active editable project.
- Opening a custom project should not silently refresh its OSM data. Refreshing
  would establish a new baseline and could affect how edits map to roads.
- Keep snapshot bytes in IndexedDB rather than putting them into the
  localStorage project GeoJSON.
- In Both mode, keep outbound and inbound routes and statistics separate;
  average only complete directional comparisons.
- Treat the active-configuration marker as the last restored configuration,
  not as a guarantee that current edits still exactly match its saved snapshot.

## Follow-up ideas

These are not implemented unless explicitly marked above:

- Add an explicit OSM snapshot refresh flow. Retain the old snapshot unless the
  new response is fetched, validated, and stored successfully; warn that
  changed OSM geometry can affect existing edits.
- Make custom projects portable across browsers/devices by including OSM
  snapshots in a versioned export/import bundle. Current snapshots are local
  to the browser profile and are not included in ordinary project exports.
- Decide whether copying a project should copy or reference its OSM snapshot.
- Add more areas as curated built-ins when there is a maintenance and data
  publishing reason; do not use a built-in solely to work around an Overpass
  outage for one custom project.
- Continue the broader analysis ideas in [Specs.md](./Specs.md), including
  area-wide average travel-time analysis with explicit direction, scope,
  weighting, and unreachable-trip behavior.
- Revisit road classifications such as local/main/alley and clarify whether
  excluded roads may still serve as trip origins or destinations.
- Consider map notes and their persistence/association with projects or
  configurations, as described in [Specs.md](./Specs.md).

## Validation notes

The frontend checks, focused tests, and production builds passed during the
work described above. The project-storage tests reached 26 passing tests in the
configuration-management work. Production builds report an existing warning
about large JavaScript chunks but complete successfully. OSM and routing
changes also received targeted tests; full backend test runs can depend on
optional geographic data fixtures.
