# Proposal: Average Additional Time for the Neighborhood

## Purpose and scope

This proposal turns the request in `C:\GIT\Outil de distance moyenne suplementaire.docx`
into an incremental implementation plan. The requested feature is a new,
neighborhood-level analysis that compares the active configuration with the
selected comparison configuration, using manually placed gateway markers on
drivable roads outside the neighborhood boundary.

The analysis is gateway-based, not an OD-demand forecast. It compares routes
between neighborhood street segments and gateways, reports signed
`comparison - baseline` changes in time and distance, and weights the
neighborhood summary by street-segment length. Keep it separate from
`Predict Impact`, which uses OD requests and reports traffic counts.
The primary output is the complete S/X route data in the spreadsheet; map
coloring and headline summaries are supporting views of that data.

The existing workbook
`C:\GIT\neighborhood_results_table_template_copie.xlsx` is part of the
reference material. Its columns cover each segment-gateway pair, both
directions, before/after route values, deltas, per-segment and per-gateway
averages, and overall weighted results. Preserve the useful calculation trace
in the export rather than exporting only the final averages.

## Contrast with the six post-fork Markdown documents

| Document | What it says | Relation to the Word plan |
|---|---|---|
| `ARCHITECTURE.md` | Describes the Svelte/Rust-WASM split, named configurations, and selectable comparison baselines. | Provides the integration model. Add a new analysis mode and a batched backend calculation; do not make gateways a new map layer or change the OSM baseline. |
| `Specs.md` | Describes named configurations, two-configuration comparison, inbound/outbound destination analysis, a future area-wide average analysis, and map notes. | Record the gateway-based calculation as its own definition. Keep the broader OD-demand analysis as a separate potential feature; notes are unrelated. |
| `IMPLEMENTATION_PLAN.md` | Lists unresolved analysis decisions, then proposes a later area-wide average travel-time analysis using OD data, configurable scopes, directions, demand weights, and unreachable-trip rules. | This proposal adopts the Word plan's manual gateways and length-weighted street-segment method as a distinct feature, not a replacement for the broader OD-demand analysis. |
| `WORK_HISTORY.md` | Records named snapshots, comparison selection, inbound/outbound destination analysis, and driving-graph eligibility as completed. It describes area-wide analysis and notes as follow-ups. | Reuse the completed baseline-selection and directed-routing behavior. The new gateway analysis, results table/export, and map labeling are not recorded as implemented. |
| `PROJECT_OSM_SNAPSHOTS.md` | Describes cached OSM snapshots for custom projects. | Independent. Do not refresh, replace, or export OSM snapshots as part of this analysis. |
| `BUILT_IN_AREAS.md` | Describes curated area assets and their loading paths. | Independent. The analysis should work for any loaded neighborhood and should not require adding a built-in area. |

## Current implementation and consistency

The repository already has several reusable pieces:

- `CompareConfigurationSelector.svelte` selects the original OSM baseline or a
  saved configuration. It is used by Route and Impact on One Destination.
- `MapModel::impact_to_one_destination` routes from/to each editable
  neighborhood road in outbound and inbound directions. Its selected
  comparison configuration is used as the baseline and the active edits as
  the comparison state.
- Impact on One Destination already offers outbound, inbound, and Both views,
  route previews, per-road hover details, and a time-ratio map visualization.
- Named configuration persistence and driving-graph road eligibility are
  implemented and documented in `WORK_HISTORY.md`.

The gateway-analysis code calculates directed results and exposes a map
workflow that places X markers on snapped exterior-road positions. It also
builds and downloads an Excel workbook with pair-level route data and a
neighborhood summary. This replaces the first implementation's interior-road
gateway selection. The current Impact on One Destination `Both` display
averages directional **time ratios** for its gradient; that is not the Word
plan's signed, absolute time/distance deltas and must not be reused as the new
tool's aggregation rule. Workbook implementation and automated serialization
tests are in place; comparison with the supplied template and performance
checks on a representative large analysis remain validation tasks.

The following direction convention is agreed and should be used consistently
in the UI, backend, tests, map labels, and workbook:

- **Outbound:** neighborhood street segment to gateway (leaving the
  neighborhood).
- **Inbound:** gateway to neighborhood street segment (entering the
  neighborhood).

This follows the Word document's explicit definitions and corrects the
reversed labels in its earlier gateway bullets.

Signed deltas use `comparison - baseline`; retain negative values, which
represent improvements. Do not clamp them to zero.

There is no gateway-count cap: keep the data table and export available
regardless of the number of selected gateway markers. Measure and address
performance for larger gateway sets rather than disabling results at an
arbitrary threshold.

Use meters for street-segment length and travel distance, and seconds for
travel time.

Users place X markers by clicking outside the selected neighborhood. Snap each
marker to the nearest drivable road position within 50 meters. Reject markers
inside or on the neighborhood boundary, on roads belonging to the selected
neighborhood, or on roads excluded from the active driving graph. Each marker
is a point along a road, so multiple gateways may share one road at different
positions.

Place each S label at the center point along its street-segment geometry, with
the label anchored on/touching the segment (not at an area or polygon
centroid).

For each segment-gateway-direction comparison, calculate a finite delta only
when a route exists in both configurations. Classify other cases explicitly:
reachable only in the baseline means "became unreachable"; reachable only in
the comparison means "became reachable"; unreachable in both means "no route
in either configuration." Exclude these cases from finite averages, but report
their counts and coverage (including length-weighted coverage). Label averages
as applying to routes reachable in both configurations. If no comparable
routes remain for a summary, show it as unavailable, not zero. Do not assign an
arbitrary penalty or silently omit unavailable routes.

## Agreed calculation contract

### Comparisons and route anchors

- The selected comparison configuration is the **baseline/before** state; the
  active configuration is the **comparison/after** state.
- For each street segment and gateway, calculate routed travel distance and
  time in both configurations. Use the existing routing results, not straight-
  line distance. Deltas are signed `after - baseline`; negative values remain
  visible as improvements.
- Anchor a street-segment route at the midpoint along that segment's
  in-neighborhood geometry. Anchor a gateway route at its user-selected,
  road-snapped X position. Both positions lie on their road geometry, matching
  the existing destination-analysis pattern of routing to/from a point on a
  road.
- Weight street segments by the length of their geometry inside the selected
  neighborhood, using meters. Route distances and segment lengths are in
  meters; travel times are in seconds.

### Aggregation and coverage

Calculate outbound and inbound summaries separately, plus a combined
two-direction headline for both additional time and distance:

1. For each segment-gateway-direction pair, compute `after - baseline` only
   when routes exist in both configurations.
2. For each segment and direction, take the unweighted mean of its comparable
   gateway deltas.
3. For each direction, calculate the neighborhood mean by weighting those
   per-segment means by the segment's in-neighborhood length. Segments with no
   comparable gateway result for that direction are not in its numeric mean.
4. For the combined headline, require both outbound and inbound routes to be
   comparable for a segment-gateway pair. Average the two signed deltas for
   that pair, average those combined pair values across gateways per segment,
   then length-weight the per-segment means. This keeps the two directions
   equally represented in the combined result. With complete route coverage,
   it is the mean of the outbound and inbound weighted averages.

Show the outbound, inbound, and combined averages, each clearly labeled as
length-weighted rather than demand-weighted. For each summary, report the
number of comparable pairs and coverage against its eligible segment/gateway
set. Pair-count coverage is comparable S/G pairs divided by all eligible S/G
pairs. Length-weighted coverage is the sum of segment lengths for comparable
S/G pairs divided by the sum of segment lengths for all eligible S/G pairs.
For the combined summary, a pair counts as comparable only when both
directions are comparable. Keep the route-status counts described above. If a
summary has no comparable routes, show it as unavailable, not zero. Never
assign arbitrary penalties or silently omit newly unreachable routes.

### S/X identifiers

Assign S1..Sn after sorting street-segment midpoints by longitude then
latitude, with a deterministic geometry tie-breaker. Assign X1..Xn to the
snapped positions in the order the user places them. Display these
positions as X1..Xn and keep this order fixed for the analysis result so
markers, table rows, and the exported workbook always agree. These are
analysis display IDs, not persistent road IDs.

### Workbook structure and formula choices

- Use the supplied workbook as the structural reference. Export a
  `Segment-Gateway Detail` sheet with one row per S/G pair, raw baseline and
  comparison values for both directions, signed deltas, route statuses, and
  the useful per-pair/per-segment/per-gateway values. Add a `Neighborhood
  Summary` sheet with the three means, coverage, selected configurations,
  units, and calculation definitions.
- Keep the useful directional before/after and delta columns, segment length,
  per-pair combined deltas, per-segment summaries, per-gateway summaries, and
  overall directional/combined results from the template.
- Per-gateway weighted summaries are supplementary diagnostics; compute the
  official neighborhood headline using the segment-first aggregation above,
  not by averaging per-gateway summaries.
- Omit the template's ambiguous P/Q mean-distance/time columns because they
  do not clearly identify whether they mean before, after, or delta and
  duplicate the raw values. Rename the AD/AE "Access index" headers to
  "Combined length-weighted mean delta" because the task requests a weighted
  inbound/outbound change, not an access index. Document these layout changes
  and their reasons on the summary sheet.
- Treat backend-calculated values as authoritative and export values rather
  than Excel formulas. This keeps the workbook consistent with the map and
  avoids a second implementation of missing-route and weighting rules.
- Use ExcelJS as a direct, declared web dependency for browser-side `.xlsx`
  generation and download. Do not rely on transitive packages or hand-build
  OOXML.

## Proposed implementation steps

Each step is a separate review point. Do not start the next step until the
current acceptance checks pass.

### Step 1: Lock the calculation contract

- Record this agreed calculation contract in `Specs.md` and align the affected
  section of `IMPLEMENTATION_PLAN.md`. Keep the broader OD-demand analysis as
  a separate future feature, not part of this gateway-based tool.
- Define a typed result contract containing S/X identifiers, route status
  (`comparable`, `became unreachable`, `became reachable`, or `unreachable in
  both`), baseline and comparison time/distance for both directions, signed
  deltas, coverage, per-segment/per-gateway aggregates, and overall aggregates.

**Verify:** Review a worked example with two gateways and a few segments by
hand; the expected direction, signed deltas, all three summary methods,
coverage denominators, and workbook headings must be unambiguous.

### Step 2: Add deterministic backend calculation

- Add a batch backend operation that accepts the selected gateway road
  positions and calculates each neighborhood segment against each selected X
  gateway in both directed orientations.
- Reuse the existing comparison router inputs and routing primitives. Keep the
  OSM router and active edits unchanged; do not issue one WASM call per
  segment-gateway pair.
- Return raw per-direction values and availability before producing UI
  summaries. Calculate signed time and distance deltas from actual route
  results.
- Keep S/G display labels out of persistent map/project IDs; assign them
  deterministically to the analysis result.

**Verify:** Add focused Rust tests on small deterministic road fixtures for
outbound versus inbound one-way behavior, baseline versus saved-configuration
comparison, excluded/unreachable routes, signed deltas, and result cardinality
for multiple gateways.

### Step 3: Implement and test aggregation

- Implement the segment-first gateway averages, length-weighted direction
  summaries, and common-coverage combined headline defined above, for time and
  distance.
- Include only finite deltas with routes available in both configurations;
  report the other route statuses and coverage alongside the averages.
- Return comparable-pair counts, route-status counts, and both pair-count and
  length-weighted coverage with the summary.
- Ensure all reported values are finite and correctly marked unavailable when
  no comparable routes remain.

**Verify:** Unit tests use hand-calculated lengths and deltas, including a
negative delta, unequal segment lengths, missing routes, and both-direction
cases. Assert exact weighted outputs, each route-status category, coverage,
and unavailable summaries when no comparable routes remain.

### Step 4: Add the analysis mode and gateway selection

- Add a dedicated mode/panel and expose it alongside existing neighborhood
  analyses.
- Reuse `CompareConfigurationSelector.svelte`; changing the baseline or active
  configuration must invalidate the result without mutating either
  configuration.
- Let the user place and remove X markers on eligible external roads. Snap
  clicks to the nearest valid road position, show X1..Xn labels, remove a
  marker when it is clicked again, show a clear error for clicks inside/on the
  neighborhood or on excluded roads, clear markers on exit, and require at
  least one valid gateway before Analyze.
- Highlight the active neighborhood with a visible boundary outline and a
  subtle interior fill while this mode is active.
- Keep the selected gateway set analysis-local unless persistence is
  explicitly approved.

**Verify:** Frontend tests cover zero/one/multiple selections, invalid gateway
feedback, changing the baseline, recalculation, and leaving/re-entering the
mode. Existing Route and destination comparisons remain unchanged.

### Step 5: Produce the analysis data

- On Analyze, send all selected X positions to the batch API and produce one
  result row for every neighborhood segment and selected gateway.
- Make the complete route data and statuses available as the primary output;
  headline summaries and map coloring are supporting views.
- Add S labels at the center point along each street-segment geometry, anchored
  on/touching the segment, and keep the X1..Xn marker labels identical to the
  gateway IDs in the result data.
- Make direction, comparison baseline, active configuration, and unavailable
  data clear in the output.
- Avoid leaving temporary highlights or result layers behind after exiting
  the mode.

**Verify:** A deterministic fixture confirms each result maps to the correct
segment, X position, label, and status. Confirm data clears on mode exit and
the selected comparison configuration is shown.

### Step 6: Add the results table and Excel export

- Build the primary `Segment-Gateway Detail` sheet from the backend result
  contract with one row per S/G pair and the agreed before/after,
  outbound/inbound, delta, status, and supplementary summary fields.
  **Implemented** in `web/src/gatewayAnalysisWorkbook.ts`.
- Add the `Neighborhood Summary` sheet and the documented template
  adjustments. **Implemented**.
- Include units, direction definitions, selected configurations, coverage,
  aggregation method, and length-weighting caveat. **Implemented**.
- Keep table generation/export available for any valid gateway count. Assess
  calculation time, workbook size, and browser memory with larger gateway sets;
  optimize the batch path or export generation if needed rather than imposing
  a fixed count limit.
- ExcelJS is a direct web dependency; export backend-calculated values rather
  than recalculating in workbook formulas. **Implemented**.

**Verify:** Automated tests check both sheet names, representative values,
stable IDs, missing routes, and that the generated workbook reopens. Still
compare a downloaded workbook with the reference template in a spreadsheet
reader, confirm labels/units/status/coverage and file name, and verify large
gateway sets still produce the export while recording performance on a
representative study area.

### Step 7: End-to-end validation and documentation

- Run focused backend tests, frontend tests, web type checks, and a production
  build after the integration steps.
- Test one-way streets, unreachable routes, multiple gateways, a saved
  configuration as baseline, active-configuration changes, and larger gateway
  sets on a representative study area.
- Update `WORK_HISTORY.md` only after behavior is implemented and verified;
  document any remaining performance or data limitations.

**Verify:** The final checks pass, and the user can reproduce the documented
worked example from selection through summary and export.

## Out of scope for this proposal

- Implementing the broader OD-demand area-wide analysis from the current
  `IMPLEMENTATION_PLAN.md`; keep it separate as a potential future feature.
- Road-classification cycling (local/main/alley), map notes, OSM snapshot
  refresh/export, and adding curated built-in areas.
- Code or dependency changes before the calculation decisions in Step 1 are
  approved.
