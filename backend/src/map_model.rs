use crate::boundary_stats::{ContextData, PreparedContextData};
use crate::geo_helpers::{
    angle_between_bearings, angle_of_pt_on_line, bearing_from_endpoint, invert_multi_polygon,
    limit_angle, linestring_intersection, split_bearing,
};
use crate::impact::Impact;
use crate::neighbourhood::{NeighbourhoodBoundary, NeighbourhoodDefinition};
use crate::route::RouterInput;
use crate::{od::DemandModel, Neighbourhood, Router};
use anyhow::Result;
use geo::{
    line_measures::InterpolatableLine, BooleanOps, Closest, ClosestPoint, Coord, Distance,
    Euclidean, Intersects, Length, LineLocatePoint, LineString, MultiLineString, MultiPolygon,
    Point, Polygon,
};
use geojson::{Feature, FeatureCollection, GeoJson, Geometry, JsonValue};
use rstar::{primitives::GeomWithData, RTree, AABB};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use utils::{buffer_aabb, osm2graph, Mercator, Tags};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ImpactDirection {
    Outbound,
    Inbound,
    Both,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GatewayRouteStatus {
    Comparable,
    BecameUnreachable,
    BecameReachable,
    UnreachableInBoth,
}

#[derive(Clone, Copy, Serialize)]
pub struct GatewayRouteMetrics {
    pub distance_m: f64,
    pub time_s: f64,
}

#[derive(Serialize)]
pub struct GatewayDirectionComparison {
    pub status: GatewayRouteStatus,
    pub baseline: Option<GatewayRouteMetrics>,
    pub comparison: Option<GatewayRouteMetrics>,
    pub delta_distance_m: Option<f64>,
    pub delta_time_s: Option<f64>,
}

#[derive(Serialize)]
pub struct GatewayPairResult {
    pub segment_id: String,
    pub segment_road: usize,
    pub gateway_id: String,
    pub gateway_road: usize,
    pub segment_length_m: f64,
    pub outbound: GatewayDirectionComparison,
    pub inbound: GatewayDirectionComparison,
    pub combined_delta_distance_m: Option<f64>,
    pub combined_delta_time_s: Option<f64>,
}

#[derive(Serialize)]
pub struct GatewaySegmentSummary {
    pub segment_id: String,
    pub segment_road: usize,
    pub center: [f64; 2],
    pub length_m: f64,
    pub outbound: GatewayAggregate,
    pub inbound: GatewayAggregate,
    pub combined: GatewayAggregate,
}

#[derive(Serialize)]
pub struct GatewayRoadSummary {
    pub gateway_id: String,
    pub gateway_road: usize,
    pub center: [f64; 2],
    pub outbound: GatewayAggregate,
    pub inbound: GatewayAggregate,
    pub combined: GatewayAggregate,
}

#[derive(Serialize)]
pub struct GatewayAggregate {
    pub mean_delta_distance_m: Option<f64>,
    pub mean_delta_time_s: Option<f64>,
    pub comparable_pairs: usize,
    pub eligible_pairs: usize,
    pub pair_coverage: Option<f64>,
    pub length_weighted_coverage: Option<f64>,
}

#[derive(Default, Serialize)]
pub struct GatewayStatusCounts {
    pub comparable: usize,
    pub became_unreachable: usize,
    pub became_reachable: usize,
    pub unreachable_in_both: usize,
}

#[derive(Serialize)]
pub struct GatewayAnalysisSummary {
    pub outbound: GatewayAggregate,
    pub inbound: GatewayAggregate,
    pub combined: GatewayAggregate,
    pub outbound_status_counts: GatewayStatusCounts,
    pub inbound_status_counts: GatewayStatusCounts,
}

#[derive(Serialize)]
pub struct GatewayAnalysisResult {
    pub segments: Vec<GatewaySegmentSummary>,
    pub gateways: Vec<GatewayRoadSummary>,
    pub pairs: Vec<GatewayPairResult>,
    pub summary: GatewayAnalysisSummary,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct GatewayRoadPosition {
    pub road_id: usize,
    pub percent_along: f64,
    pub center: [f64; 2],
}

struct GatewayRoadAnchor {
    road: RoadID,
    percent_along: f64,
    center: Coord,
    length_m: f64,
}

impl GatewayStatusCounts {
    fn add(&mut self, status: GatewayRouteStatus) {
        match status {
            GatewayRouteStatus::Comparable => self.comparable += 1,
            GatewayRouteStatus::BecameUnreachable => self.became_unreachable += 1,
            GatewayRouteStatus::BecameReachable => self.became_reachable += 1,
            GatewayRouteStatus::UnreachableInBoth => self.unreachable_in_both += 1,
        }
    }
}

fn road_anchor(map: &MapModel, boundary: &Polygon, road: RoadID) -> Option<(Coord, f64, f64)> {
    let clipped = boundary.clip(
        &MultiLineString(vec![map.get_r(road).linestring.clone()]),
        false,
    );
    let length_m = Euclidean.length(&clipped);
    if !length_m.is_finite() || length_m <= 0.0 {
        return None;
    }

    let mut remaining = length_m / 2.0;
    for line in &clipped.0 {
        let line_length = Euclidean.length(line);
        if line_length <= 0.0 {
            continue;
        }
        if remaining <= line_length {
            let point = line.point_at_ratio_from_start(&Euclidean, remaining / line_length)?;
            let percent_along = map.get_r(road).linestring.line_locate_point(&point)?;
            return Some((point.into(), length_m, percent_along));
        }
        remaining -= line_length;
    }
    None
}

fn compare_line_strings(a: &LineString, b: &LineString) -> std::cmp::Ordering {
    for (a_coord, b_coord) in a.0.iter().zip(&b.0) {
        let ordering = a_coord
            .x
            .total_cmp(&b_coord.x)
            .then_with(|| a_coord.y.total_cmp(&b_coord.y));
        if !ordering.is_eq() {
            return ordering;
        }
    }
    a.0.len().cmp(&b.0.len())
}

fn coord_to_wgs84_array(map: &MapModel, coord: Coord) -> [f64; 2] {
    let point = map.mercator.pt_to_wgs84(coord);
    [point.x, point.y]
}

fn route_metrics(
    router: &Router,
    router_input: &impl RouterInput,
    start: Position,
    end: Position,
    map: &MapModel,
) -> Option<GatewayRouteMetrics> {
    if start == end {
        return router_input
            .is_in_driving_graph(start.road)
            .then_some(GatewayRouteMetrics {
                distance_m: 0.0,
                time_s: 0.0,
            });
    }

    let route = router.route_from_positions(router_input, start, end)?;
    let (distance_m, time_s) = route.get_distance_and_time(map);
    Some(GatewayRouteMetrics { distance_m, time_s })
}

fn gateway_direction_comparison(
    baseline: Option<GatewayRouteMetrics>,
    comparison: Option<GatewayRouteMetrics>,
) -> GatewayDirectionComparison {
    let (status, delta_distance_m, delta_time_s) = match (baseline, comparison) {
        (Some(before), Some(after)) => (
            GatewayRouteStatus::Comparable,
            Some(after.distance_m - before.distance_m),
            Some(after.time_s - before.time_s),
        ),
        (Some(_), None) => (GatewayRouteStatus::BecameUnreachable, None, None),
        (None, Some(_)) => (GatewayRouteStatus::BecameReachable, None, None),
        (None, None) => (GatewayRouteStatus::UnreachableInBoth, None, None),
    };
    GatewayDirectionComparison {
        status,
        baseline,
        comparison,
        delta_distance_m,
        delta_time_s,
    }
}

fn aggregate_gateway_values(
    values: impl IntoIterator<Item = (Option<(f64, f64)>, f64)>,
    eligible_pairs: usize,
    eligible_weight: f64,
) -> GatewayAggregate {
    let values = values.into_iter().collect::<Vec<_>>();
    let comparable_pairs = values.iter().filter(|(value, _)| value.is_some()).count();
    let comparable_weight = values
        .iter()
        .filter_map(|(value, weight)| value.map(|_| *weight))
        .sum();
    aggregate_gateway_values_with_coverage(
        values,
        comparable_pairs,
        eligible_pairs,
        comparable_weight,
        eligible_weight,
    )
}

fn aggregate_gateway_values_with_coverage(
    values: impl IntoIterator<Item = (Option<(f64, f64)>, f64)>,
    comparable_pairs: usize,
    eligible_pairs: usize,
    comparable_weight: f64,
    eligible_weight: f64,
) -> GatewayAggregate {
    let mut weighted_distance = 0.0;
    let mut weighted_time = 0.0;
    let mut total_weight = 0.0;
    for (value, weight) in values {
        if let Some((distance, time)) = value {
            weighted_distance += distance * weight;
            weighted_time += time * weight;
            total_weight += weight;
        }
    }
    GatewayAggregate {
        mean_delta_distance_m: (total_weight > 0.0).then_some(weighted_distance / total_weight),
        mean_delta_time_s: (total_weight > 0.0).then_some(weighted_time / total_weight),
        comparable_pairs,
        eligible_pairs,
        pair_coverage: (eligible_pairs > 0)
            .then_some(comparable_pairs as f64 / eligible_pairs as f64),
        length_weighted_coverage: (eligible_weight > 0.0)
            .then_some(comparable_weight / eligible_weight),
    }
}

fn add_route_comparison_properties(
    feature: &mut Feature,
    direction: &str,
    comparison: Option<(f64, f64, f64, f64)>,
) -> Option<f64> {
    feature.set_property(format!("{direction}_available"), comparison.is_some());
    let Some((distance_before, time_before, distance_after, time_after)) = comparison else {
        return None;
    };

    feature.set_property(format!("{direction}_distance_before"), distance_before);
    feature.set_property(format!("{direction}_time_before"), time_before);
    feature.set_property(format!("{direction}_distance_after"), distance_after);
    feature.set_property(format!("{direction}_time_after"), time_after);

    let time_ratio = time_after / time_before;
    feature.set_property(format!("{direction}_time_ratio"), time_ratio);
    Some(time_ratio)
}

#[derive(Serialize, Deserialize)]
pub struct MapModel {
    pub roads: Vec<Road>,
    pub intersections: Vec<Intersection>,
    pub bus_routes_on_roads: HashMap<osm_reader::WayID, Vec<String>>,
    // All geometry stored in worldspace, including rtrees
    pub mercator: Mercator,
    pub boundary_wgs84: MultiPolygon,
    pub closest_road: RTree<GeomWithData<LineString, RoadID>>,
    pub closest_intersection: RTree<GeomWithData<Point, IntersectionID>>,
    /// Seconds since the epoch
    pub osm_timestamp: Option<i64>,

    // Only those acting as severances; above or belowground don't count
    pub railways: Vec<LineString>,
    pub waterways: Vec<LineString>,

    // TODO Wasteful, can share some
    pub router_before: Router,
    // Calculated lazily. Changes with edits and main_road_penalty.
    pub router_after: Option<Router>,
    // Calculated lazily for the selected comparison configuration.
    pub router_before_with_penalty: Option<Router>,
    #[serde(skip)]
    pub(crate) comparison_configuration: Option<ComparisonConfiguration>,

    // Just from the basemap, existing filters
    pub original_modal_filters: BTreeMap<RoadID, ModalFilter>,
    pub modal_filters: BTreeMap<RoadID, ModalFilter>,
    pub diagonal_filters: BTreeMap<IntersectionID, DiagonalFilter>,

    /// Indexed by IntersectionID. For each intersection, a list of (from, to) roads that are not
    /// allowed. May be redundant with the road TravelFlow.
    pub turn_restrictions: Vec<Vec<(RoadID, RoadID)>>,
    pub original_turn_restrictions: Vec<Vec<(RoadID, RoadID)>>,

    // Every road is filled out
    pub travel_flows: BTreeMap<RoadID, TravelFlow>,
    pub is_main_road: BTreeMap<RoadID, bool>,
    #[serde(skip)]
    pub is_in_driving_graph: BTreeMap<RoadID, bool>,

    // Not optional, but wrapped for the borrow checker
    #[serde(skip)]
    pub impact: Option<Impact>,
    pub demand: Option<DemandModel>,

    // TODO Keep edits / state here or not?
    #[serde(skip)]
    pub undo_stack: Vec<Command>,
    #[serde(skip)]
    pub redo_stack: Vec<Command>,
    pub boundaries: BTreeMap<String, NeighbourhoodBoundary>,

    // Only present in serialized MapModels
    pub serialized_context_data: Option<ContextData>,
    // Only present after finish_loading
    #[serde(skip)]
    pub context_data: Option<PreparedContextData>,

    // Only present after finish_loading
    pub project_details: Option<ProjectDetails>,

    #[serde(skip)]
    pub hide_unimportant_cells: bool,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RoadID(pub usize);
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct IntersectionID(pub usize);

impl fmt::Display for RoadID {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Road #{}", self.0)
    }
}

impl fmt::Display for IntersectionID {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Intersection #{}", self.0)
    }
}

/// A segment of a road network - no intersections happen *within* a `Road`.
/// An osm Way is divided into potentially multiple `Road`s
#[derive(Clone, Serialize, Deserialize)]
pub struct Road {
    pub id: RoadID,
    pub src_i: IntersectionID,
    pub dst_i: IntersectionID,
    pub way: osm_reader::WayID,
    pub linestring: LineString,
    pub tags: Tags,
    pub speed_mph: f64,
}

impl fmt::Debug for Road {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct(&format!(
            "r({id}): i({src})-->i({dst})",
            id = self.id.0,
            src = self.src_i.0,
            dst = self.dst_i.0
        ))
        .field("way", &self.way.to_string())
        .field("linestring", &self.linestring)
        .field("tags", &self.tags)
        .field("speed_mph", &self.speed_mph)
        .finish()
    }
}

impl Road {
    /// By the road's existing OSM classification, is it a main road?
    pub fn is_severance(&self) -> bool {
        // PERF: is_any/has_any should take a const slice, not an owned vec... though maybe
        // the compiler is smart enough to optimize this.
        self.tags.is_any(
            "highway",
            vec![
                "motorway",
                "motorway_link",
                "trunk",
                "trunk_link",
                "primary",
                "primary_link",
                "secondary",
                "secondary_link",
                "tertiary",
                "tertiary_link",
            ],
        )
    }
}

/// Connection between `Road` (segments).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Intersection {
    pub id: IntersectionID,
    pub node: osm_reader::NodeID,
    pub point: Point,
    // Ordered clockwise from North
    pub roads: Vec<RoadID>,
}

impl Intersection {
    pub(crate) fn from_graph(mut value: osm2graph::Intersection, roads: &[Road]) -> Self {
        // Sort intersection roads clockwise, starting from North
        value.edges.sort_by_cached_key(|road_id| {
            let road = &roads[road_id.0];
            let bearing = bearing_from_endpoint(value.point, &road.linestring);
            // work around that f64 is not Ord
            debug_assert!(
                bearing.is_finite(),
                "Assuming bearing output is always 0...360, this shouldn't happen"
            );
            (bearing * 1e6) as i64
        });

        Intersection {
            id: IntersectionID(value.id.0),
            point: value.point,
            node: value.osm_node,
            roads: value.edges.into_iter().map(|e| RoadID(e.0)).collect(),
        }
    }

    /// Starting from `from_r` at this intersection, where can we go?
    pub fn allowed_movements_from<'a>(
        &'a self,
        from_r: RoadID,
        router_input: &'a impl RouterInput,
    ) -> impl Iterator<Item = (RoadID, Direction)> + 'a {
        debug_assert!(
            self.roads.contains(&from_r),
            "{from_r:?} is not connected to intersection {self:?}"
        );
        let from_road = router_input.get_r(from_r);
        self.roads.iter().filter_map(move |road_id| {
            let to_road = router_input.get_r(*road_id);
            if to_road.id == from_road.id {
                return None;
            }
            if router_input.has_modal_filter(to_road.id)
                || !router_input.is_in_driving_graph(from_road.id)
                || !router_input.is_in_driving_graph(to_road.id)
            {
                return None;
            }
            if router_input
                .turn_restrictions(self.id)
                .contains(&(from_r, to_road.id))
            {
                return None;
            }
            if let Some(diagonal_filter) = router_input.diagonal_filter(self.id) {
                if !diagonal_filter.allows_movement(&(from_road.id, to_road.id)) {
                    return None;
                }
            }
            let travel_flow = router_input.travel_flow(to_road.id);
            if self.id == to_road.src_i && travel_flow.flows_forwards() {
                Some((to_road.id, Direction::Forwards))
            } else if self.id == to_road.dst_i && travel_flow.flows_backwards() {
                Some((to_road.id, Direction::Backwards))
            } else {
                None
            }
        })
    }

    /// Where can we start from to reach `to_r` through this intersection?
    pub fn allowed_movements_to<'a>(
        &'a self,
        to_r: RoadID,
        router_input: &'a impl RouterInput,
    ) -> impl Iterator<Item = (RoadID, Direction)> + 'a {
        debug_assert!(
            self.roads.contains(&to_r),
            "{to_r:?} is not connected to intersection {self:?}"
        );
        let to_road = router_input.get_r(to_r);
        self.roads.iter().filter_map(move |road_id| {
            let from_road = router_input.get_r(*road_id);
            if from_road.id == to_road.id {
                return None;
            }
            if router_input.has_modal_filter(from_road.id)
                || !router_input.is_in_driving_graph(from_road.id)
                || !router_input.is_in_driving_graph(to_road.id)
            {
                return None;
            }
            if router_input
                .turn_restrictions(self.id)
                .contains(&(from_road.id, to_r))
            {
                return None;
            }
            if let Some(diagonal_filter) = router_input.diagonal_filter(self.id) {
                if !diagonal_filter.allows_movement(&(from_road.id, to_road.id)) {
                    return None;
                }
            }
            // Note this method is almost identical to allowed_movements_from, except for flipping
            // directions here
            let travel_flow = router_input.travel_flow(from_road.id);
            if self.id == from_road.src_i && travel_flow.flows_forwards() {
                Some((from_road.id, Direction::Backwards))
            } else if self.id == from_road.dst_i && travel_flow.flows_backwards() {
                Some((from_road.id, Direction::Forwards))
            } else {
                None
            }
        })
    }

    pub fn allowed_movements(&self, router_input: &impl RouterInput) -> Vec<(RoadID, RoadID)> {
        let mut movements = vec![];
        for from_r in &self.roads {
            for (to_r, _) in self.allowed_movements_from(*from_r, router_input) {
                movements.push((*from_r, to_r))
            }
        }
        movements
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDetails {
    pub app_focus: String,
    pub study_area_name: Option<String>,
    pub project_name: String,
    pub db_schema_version: u32,
}

pub(crate) struct ComparisonConfiguration {
    modal_filters: BTreeMap<RoadID, ModalFilter>,
    diagonal_filters: BTreeMap<IntersectionID, DiagonalFilter>,
    turn_restrictions: Vec<Vec<(RoadID, RoadID)>>,
    travel_flows: BTreeMap<RoadID, TravelFlow>,
    is_in_driving_graph: BTreeMap<RoadID, bool>,
}

impl MapModel {
    /// Call with bytes of an osm.pbf or osm.xml string. This returns a serializable form of
    /// MapModel, not ready for use until `finish_loading`.
    pub fn create_serialized(
        input_bytes: &[u8],
        boundary_wgs84: MultiPolygon,
        demand: Option<DemandModel>,
        context_data: Option<ContextData>,
    ) -> Result<MapModel> {
        crate::create::create_from_osm(input_bytes, boundary_wgs84, demand, context_data)
    }

    /// After deserializing, this must be called before the MapModel can be fully used.
    pub fn finish_loading(&mut self, project_details: ProjectDetails) {
        assert!(
            self.project_details.is_none(),
            "finish_loading called twice"
        );
        self.project_details = Some(project_details);
        for road in &self.roads {
            self.is_in_driving_graph.entry(road.id).or_insert(true);
        }

        if let Some(context_data_wgs84) = self.serialized_context_data.take() {
            info!("Preparing context data");
            self.context_data = Some(context_data_wgs84.into_prepared(&self.mercator));
        }

        self.impact = Some(Impact::default());
    }

    pub fn get_r(&self, r: RoadID) -> &Road {
        &self.roads[r.0]
    }

    pub fn get_i(&self, i: IntersectionID) -> &Intersection {
        &self.intersections[i.0]
    }

    pub fn add_modal_filter(
        &mut self,
        pt: Coord,
        candidate_roads: Option<Vec<RoadID>>,
        kind: FilterKind,
    ) {
        let cmd = self.do_edit(self.add_modal_filter_cmd(pt, candidate_roads, kind));
        self.undo_stack.push(cmd);
        self.redo_stack.clear();
        self.after_edited();
    }

    fn add_modal_filter_cmd(
        &self,
        pt: Coord,
        candidate_roads: Option<Vec<RoadID>>,
        mut kind: FilterKind,
    ) -> Command {
        let (r, percent_along) = self.closest_point_on_road(pt, candidate_roads).unwrap();
        if self.get_bus_routes_on_road(r).is_some() && kind != FilterKind::BusGate {
            info!("Using a BusGate instead of {kind:?} for a road");
            kind = FilterKind::BusGate;
        }
        Command::SetModalFilter(
            r,
            Some(ModalFilter {
                percent_along,
                kind,
            }),
        )
    }

    fn closest_point_on_road(
        &self,
        click_pt: Coord,
        candidate_roads: Option<Vec<RoadID>>,
    ) -> Option<(RoadID, f64)> {
        // If candidate_roads is not specified, search around the point with a generous buffer
        let roads = candidate_roads.unwrap_or_else(|| {
            let bbox = buffer_aabb(AABB::from_point(click_pt.into()), 50.0);
            self.closest_road
                .locate_in_envelope_intersecting(&bbox)
                .map(|r| r.data)
                .collect()
        });

        roads
            .into_iter()
            .filter_map(|r| {
                let road = self.get_r(r);
                if let Some(hit_pt) = match road.linestring.closest_point(&click_pt.into()) {
                    Closest::Intersection(pt) => Some(pt),
                    Closest::SinglePoint(pt) => Some(pt),
                    Closest::Indeterminate => None,
                } {
                    let score = Euclidean.distance(click_pt, hit_pt.0);
                    let percent_along = road.linestring.line_locate_point(&hit_pt).unwrap();
                    Some(((score * 100.0) as usize, road.id, percent_along))
                } else {
                    None
                }
            })
            .min_by_key(|pair| pair.0)
            .map(|pair| (pair.1, pair.2))
    }

    fn most_similar_linestring(&self, linestring: &LineString) -> RoadID {
        // TODO Detect many possible cases of OSM data changing. Could at least compare the length
        // of the candidate. Decide how to handle possible splits/merges.
        self.roads
            .iter()
            .min_by_key(|r| {
                let diff1 = Euclidean.distance(
                    r.linestring.points().next().unwrap(),
                    linestring.points().next().unwrap(),
                );
                let diff2 = Euclidean.distance(
                    r.linestring.points().last().unwrap(),
                    linestring.points().last().unwrap(),
                );
                ((diff1 + diff2) * 100.0) as usize
            })
            .unwrap()
            .id
    }

    fn after_edited(&mut self) {
        self.router_after = None;
        self.impact.as_mut().unwrap().invalidate_after_edits();
    }

    pub fn add_many_modal_filters(
        &mut self,
        along_line: LineString,
        candidate_roads: &BTreeSet<RoadID>,
        kind: FilterKind,
    ) {
        let mut edits = Vec::new();
        for r in candidate_roads {
            let road = self.get_r(*r);
            if let Some(percent_along) = linestring_intersection(&road.linestring, &along_line) {
                let mut use_kind = kind;
                if self.get_bus_routes_on_road(*r).is_some() && kind != FilterKind::BusGate {
                    info!("Using a BusGate instead of {kind:?} for a road");
                    use_kind = FilterKind::BusGate;
                }

                edits.push(Command::SetModalFilter(
                    *r,
                    Some(ModalFilter {
                        percent_along,
                        kind: use_kind,
                    }),
                ));
            }
        }
        let cmd = self.do_edit(Command::Multiple(edits));
        self.undo_stack.push(cmd);
        self.redo_stack.clear();
        self.after_edited();
    }

    pub fn delete_modal_filter(&mut self, r: RoadID) {
        let cmd = self.do_edit(Command::SetModalFilter(r, None));
        self.undo_stack.push(cmd);
        self.redo_stack.clear();
        self.after_edited();
    }

    pub fn add_diagonal_filter(&mut self, i: IntersectionID) {
        let intersection = self.get_i(i);
        let diagonal_filter = DiagonalFilter::new(intersection, false, self);
        let cmd = Command::SetDiagonalFilter(i, Some(diagonal_filter));
        let undo_cmd = self.do_edit(cmd);
        self.undo_stack.push(undo_cmd);
        self.redo_stack.clear();
        self.after_edited();
    }

    pub fn rotate_diagonal_filter(&mut self, i: IntersectionID) {
        let intersection = self.get_i(i);
        let diagonal_filter = DiagonalFilter::new(intersection, true, self);
        let cmd = Command::SetDiagonalFilter(i, Some(diagonal_filter));
        let undo_cmd = self.do_edit(cmd);
        self.undo_stack.push(undo_cmd);
        self.redo_stack.clear();
        self.after_edited();
    }

    pub fn delete_diagonal_filter(&mut self, i: IntersectionID) {
        let cmd = Command::SetDiagonalFilter(i, None);
        let undo_cmd = self.do_edit(cmd);
        self.undo_stack.push(undo_cmd);
        self.redo_stack.clear();
        self.after_edited();
    }

    pub fn add_turn_restriction(&mut self, from: RoadID, to: RoadID) -> Result<()> {
        let from = self.get_r(from);
        let to = self.get_r(to);
        let i = if from.src_i == to.src_i || from.src_i == to.dst_i {
            from.src_i
        } else if from.dst_i == to.src_i || from.dst_i == to.dst_i {
            from.dst_i
        } else {
            bail!("{} and {} don't share an intersection", from.id, to.id);
        };

        let mut restrictions = self.turn_restrictions[i.0].clone();
        if restrictions.contains(&(from.id, to.id)) {
            // The frontend should never do this, but just be idempotent
            return Ok(());
        }
        restrictions.push((from.id, to.id));

        let cmd = Command::SetTurnRestrictions(i, restrictions);
        let undo_cmd = self.do_edit(cmd);
        self.undo_stack.push(undo_cmd);
        self.redo_stack.clear();
        self.after_edited();
        Ok(())
    }

    pub fn delete_turn_restriction(
        &mut self,
        i: IntersectionID,
        from: RoadID,
        to: RoadID,
    ) -> Result<()> {
        let mut restrictions = self.turn_restrictions[i.0].clone();
        restrictions.retain(|(a, b)| (*a, *b) != (from, to));

        let cmd = Command::SetTurnRestrictions(i, restrictions);
        let undo_cmd = self.do_edit(cmd);
        self.undo_stack.push(undo_cmd);
        self.redo_stack.clear();
        self.after_edited();
        Ok(())
    }

    pub fn toggle_travel_flow(&mut self, r: RoadID) {
        let dir = match self.travel_flows[&r] {
            TravelFlow::FORWARDS => TravelFlow::BACKWARDS,
            TravelFlow::BACKWARDS => TravelFlow::BothWays,
            TravelFlow::BothWays => TravelFlow::FORWARDS,
        };
        let cmd = self.do_edit(Command::SetTravelFlow(r, dir));
        self.undo_stack.push(cmd);
        self.redo_stack.clear();
        self.after_edited();
    }

    pub fn toggle_main_road(&mut self, r: RoadID) {
        let is_main_road = !self.is_main_road[&r];
        let cmd = self.do_edit(Command::SetMainRoad(r, is_main_road));
        self.undo_stack.push(cmd);
        self.redo_stack.clear();
        self.after_edited();
    }

    pub fn toggle_driving_graph(&mut self, r: RoadID) {
        let is_in_driving_graph = !self.is_in_driving_graph[&r];
        let cmd = self.do_edit(Command::SetDrivingGraph(r, is_in_driving_graph));
        self.undo_stack.push(cmd);
        self.redo_stack.clear();
        self.after_edited();
    }

    pub fn set_main_roads(
        &mut self,
        neighbourhood: &Neighbourhood,
        intersections: Vec<IntersectionID>,
        make_main_road: bool,
    ) {
        let mut roads = HashSet::new();
        for pair in intersections.windows(2) {
            if let Some(road) = self.find_road_between(pair[0], pair[1]) {
                roads.insert(road.id);
            }
        }

        // These roads could go outside this neighbourhood. Just intersect with this
        // neighbourhood's main or interior roads to find the ones to change.
        let cmds = if make_main_road {
            neighbourhood
                .interior_roads
                .iter()
                .filter(|r| roads.contains(r))
                .map(|r| Command::SetMainRoad(*r, true))
                .collect::<Vec<_>>()
        } else {
            neighbourhood
                .main_roads
                .iter()
                .filter(|r| roads.contains(r))
                .map(|r| Command::SetMainRoad(*r, false))
                .collect::<Vec<_>>()
        };
        if cmds.is_empty() {
            return;
        }
        let undo_cmd = self.do_edit(Command::Multiple(cmds));
        self.undo_stack.push(undo_cmd);
        self.redo_stack.clear();
        self.after_edited();
    }

    pub fn erase_all_main_roads(&mut self, neighbourhood: &Neighbourhood) {
        let cmds = neighbourhood
            .main_roads
            .iter()
            .map(|r| Command::SetMainRoad(*r, false))
            .collect::<Vec<_>>();
        if cmds.is_empty() {
            return;
        }
        let undo_cmd = self.do_edit(Command::Multiple(cmds));
        self.undo_stack.push(undo_cmd);
        self.redo_stack.clear();
        self.after_edited();
    }

    // Returns the command to undo this one
    fn do_edit(&mut self, cmd: Command) -> Command {
        match cmd {
            Command::SetModalFilter(r, filter) => {
                let prev = self.modal_filters.get(&r).cloned();
                if let Some(filter) = filter {
                    info!("added a filter to {r} at {:.1}%", filter.percent_along);
                    self.modal_filters.insert(r, filter);
                } else {
                    info!("deleted a filter from {r}");
                    self.modal_filters.remove(&r);
                }
                Command::SetModalFilter(r, prev)
            }
            Command::SetDiagonalFilter(i, filter) => {
                let prev = self.diagonal_filters.get(&i).cloned();
                if let Some(filter) = filter {
                    info!("added filter to {i:?}: {filter:?}");
                    self.diagonal_filters.insert(i, filter);
                } else {
                    let filter = self.diagonal_filters.remove(&i);
                    info!("removed filter from {i:?}: {filter:?}");
                }
                Command::SetDiagonalFilter(i, prev)
            }
            Command::SetTravelFlow(r, dir) => {
                info!("changed travel flow of {r} to {}", dir.to_string());
                let prev = self.travel_flows[&r];
                self.travel_flows.insert(r, dir);
                Command::SetTravelFlow(r, prev)
            }
            Command::SetMainRoad(r, is_main_road) => {
                info!("changed {r} to now be a main road = {is_main_road}");
                self.is_main_road.insert(r, is_main_road);
                Command::SetMainRoad(r, !is_main_road)
            }
            Command::SetDrivingGraph(r, is_in_driving_graph) => {
                let prev = self.is_in_driving_graph[&r];
                info!("changed {r} in driving graph = {is_in_driving_graph}");
                self.is_in_driving_graph.insert(r, is_in_driving_graph);
                Command::SetDrivingGraph(r, prev)
            }
            Command::SetTurnRestrictions(i, mut restrictions) => {
                std::mem::swap(&mut self.turn_restrictions[i.0], &mut restrictions);
                Command::SetTurnRestrictions(i, restrictions)
            }
            Command::Multiple(list) => {
                let undo_list = list.into_iter().map(|cmd| self.do_edit(cmd)).collect();
                Command::Multiple(undo_list)
            }
        }
    }

    /// Returns the command that was reverted.
    pub fn undo(&mut self) -> Option<Command> {
        // The UI shouldn't call this when the stack is empty, but when holding down the redo key,
        // it doesn't update fast enough
        let cmd = self.undo_stack.pop()?;
        let redo_cmd = self.do_edit(cmd.clone());
        self.redo_stack.push(redo_cmd);
        self.after_edited();
        Some(cmd)
    }

    /// Returns the command that was applied.
    pub fn redo(&mut self) -> Option<Command> {
        let cmd = self.redo_stack.pop()?;
        let undo_cmd = self.do_edit(cmd.clone());
        self.undo_stack.push(undo_cmd);
        self.after_edited();
        Some(cmd)
    }

    // NOTE: this method is used both for saving and for serializing to the frontend,
    // but for ModalFilters and DiagonalFilters we need different information in each case. It might be good
    // to split up this functionality
    pub fn filters_to_gj(&self) -> FeatureCollection {
        let mut features = Vec::new();
        for (r, filter) in &self.modal_filters {
            let road = self.get_r(*r);
            let pt = road
                .linestring
                .point_at_ratio_from_start(&Euclidean, filter.percent_along)
                .unwrap();
            let angle = limit_angle(angle_of_pt_on_line(&road.linestring, pt.into()) + 90.0);
            let mut f = self.mercator.to_wgs84_gj(&pt);
            f.set_property("filter_kind", filter.kind.to_string());
            f.set_property("road", r.0);
            f.set_property("angle", angle);
            f.set_property("edited", Some(filter) != self.original_modal_filters.get(r));
            features.push(f);
        }
        for (i, filter) in &self.diagonal_filters {
            let intersection = self.get_i(*i);
            let mut f = self.mercator.to_wgs84_gj(&intersection.point);
            f.set_property("filter_kind", FilterKind::DiagonalFilter.to_string());
            f.set_property("intersection_id", i.0);
            f.set_property("filter", filter);
            // part of being a "filter"
            f.set_property("edited", true);
            features.push(f);
        }
        FeatureCollection {
            features,
            bbox: None,
            foreign_members: None,
        }
    }

    /// Because ids like RoadID and IntersectionID aren't guaranteed to be stable across loads,
    /// we use more permanent markers like GPS points to map to features.
    pub fn to_savefile(&self) -> FeatureCollection {
        // Edited filters only
        let mut gj = self.filters_to_gj();
        gj.features
            .retain(|f| f.property("edited").unwrap().as_bool().unwrap());
        for f in &mut gj.features {
            f.set_property("kind", "modal_filter");
            f.remove_property("road");
        }

        // Look for any basemap filters that were deleted entirely
        for (r, filter) in &self.original_modal_filters {
            if self.modal_filters.contains_key(r) {
                continue;
            }
            let pt = self
                .get_r(*r)
                .linestring
                .point_at_ratio_from_start(&Euclidean, filter.percent_along)
                .unwrap();
            let mut f = self.mercator.to_wgs84_gj(&pt);
            f.set_property("kind", "deleted_existing_modal_filter");
            gj.features.push(f);
        }

        // Any travel flow or main road edits
        for r in &self.roads {
            if self.travel_flows[&r.id] != TravelFlow::from_osm(&r.tags) {
                let mut f = self.mercator.to_wgs84_gj(&r.linestring);
                f.set_property("kind", "travel_flow");
                f.set_property("travel_flow", self.travel_flows[&r.id].to_string());
                gj.features.push(f);
            }

            if self.is_main_road[&r.id] != r.is_severance() {
                let mut f = self.mercator.to_wgs84_gj(&r.linestring);
                f.set_property("kind", "main_road");
                f.set_property("is_main_road", self.is_main_road[&r.id]);
                gj.features.push(f);
            }
            if !self.is_in_driving_graph[&r.id] {
                let mut f = self.mercator.to_wgs84_gj(&r.linestring);
                f.set_property("kind", "driving_graph");
                f.set_property("is_in_driving_graph", false);
                gj.features.push(f);
            }
        }

        // Edited turn restrictions only
        for (idx, turn_restrictions) in self.turn_restrictions.iter().enumerate() {
            for (from, to) in turn_restrictions {
                if self.original_turn_restrictions[idx].contains(&(*from, *to)) {
                    continue;
                }

                let intersection = self.get_i(IntersectionID(idx));
                let mut f = self.mercator.to_wgs84_gj(&intersection.point);
                f.set_property("kind", "turn_restriction");
                // Identify the two roads by their absolute bearings
                let (abs_bearing_1, abs_bearing_2) =
                    intersection.bearing_of_roads(self.get_r(*from), self.get_r(*to));
                f.set_property("bearing1", abs_bearing_1.round());
                f.set_property("bearing2", abs_bearing_2.round());
                gj.features.push(f);
            }
        }

        // Look for any basemap turn restrictions that were deleted
        for (idx, turn_restrictions) in self.original_turn_restrictions.iter().enumerate() {
            for (from, to) in turn_restrictions {
                if self.turn_restrictions[idx].contains(&(*from, *to)) {
                    continue;
                }

                let intersection = self.get_i(IntersectionID(idx));
                let mut f = self.mercator.to_wgs84_gj(&intersection.point);
                f.set_property("kind", "deleted_existing_turn_restriction");
                let (abs_bearing_1, abs_bearing_2) =
                    intersection.bearing_of_roads(self.get_r(*from), self.get_r(*to));
                f.set_property("bearing1", abs_bearing_1.round());
                f.set_property("bearing2", abs_bearing_2.round());
                gj.features.push(f);
            }
        }

        for neighbourhood_boundary in self.boundaries.values() {
            // we don't save the derived "stats" just the boundary definition
            gj.features
                .push(neighbourhood_boundary.definition.to_feature(self))
        }

        let mut f = Feature::from(Geometry::from(&self.boundary_wgs84));
        f.set_property("kind", "study_area_boundary");
        gj.features.push(f);

        gj.foreign_members = Some(
            // The features are elements within the study area, we store properties of the
            // project itself as foreign members.
            serde_json::json!(self
                .project_details
                .as_ref()
                .expect("finish_loading never called"))
            .as_object()
            .unwrap()
            .to_owned(),
        );
        gj
    }

    pub fn set_comparison_configuration(
        &mut self,
        snapshot: Option<FeatureCollection>,
    ) -> Result<()> {
        let Some(snapshot) = snapshot else {
            self.comparison_configuration = None;
            self.router_before_with_penalty = None;
            return Ok(());
        };

        let active_savefile = self.to_savefile();
        let undo_stack = std::mem::take(&mut self.undo_stack);
        let redo_stack = std::mem::take(&mut self.redo_stack);

        let comparison_configuration =
            self.load_savefile(snapshot)
                .map(|()| ComparisonConfiguration {
                    modal_filters: self.modal_filters.clone(),
                    diagonal_filters: self.diagonal_filters.clone(),
                    turn_restrictions: self.turn_restrictions.clone(),
                    travel_flows: self.travel_flows.clone(),
                    is_in_driving_graph: self.is_in_driving_graph.clone(),
                });
        let restore_result = self.load_savefile(active_savefile);

        self.undo_stack = undo_stack;
        self.redo_stack = redo_stack;
        self.router_before_with_penalty = None;
        restore_result?;
        self.comparison_configuration = Some(comparison_configuration?);
        Ok(())
    }

    pub fn load_savefile(&mut self, gj: FeatureCollection) -> Result<()> {
        // Clear previous state
        self.boundaries.clear();
        self.modal_filters = self.original_modal_filters.clone();
        self.diagonal_filters.clear();
        self.turn_restrictions = self.original_turn_restrictions.clone();
        for (r, dir) in &mut self.travel_flows {
            *dir = TravelFlow::from_osm(&self.roads[r.0].tags);
        }
        for (r, is_main_road) in &mut self.is_main_road {
            *is_main_road = self.roads[r.0].is_severance();
        }
        for is_in_driving_graph in self.is_in_driving_graph.values_mut() {
            *is_in_driving_graph = true;
        }
        self.undo_stack.clear();
        self.redo_stack.clear();

        // Filters could be defined for multiple neighbourhoods, not just the one
        // in the savefile
        let mut cmds = Vec::new();

        for f in gj.features {
            match f
                .property("kind")
                .expect("savefile feature missing `kind`")
                .as_str()
                .unwrap()
            {
                "modal_filter" => {
                    let kind = FilterKind::from_string(get_str_prop(&f, "filter_kind")?)?;
                    let gj_pt: Point = f.geometry.as_ref().unwrap().try_into()?;
                    match kind {
                        FilterKind::DiagonalFilter => {
                            let i = {
                                let pt = self.mercator.pt_to_mercator(gj_pt.into());
                                self.closest_intersection
                                    .nearest_neighbor(&Point(pt))
                                    .expect("intersection near saved editable intersection")
                                    .data
                            };
                            let intersection = self.get_i(i);
                            let filter = f.property("filter").unwrap().as_object().unwrap();
                            let is_rotated = filter
                                .get("is_rotated")
                                .expect("missing is_rotated")
                                .as_bool()
                                .expect("expected a bool");

                            let diagonal_filter =
                                DiagonalFilter::new(intersection, is_rotated, self);
                            self.diagonal_filters
                                .insert(intersection.id, diagonal_filter);
                        }
                        _ => {
                            cmds.push(self.add_modal_filter_cmd(
                                self.mercator.pt_to_mercator(gj_pt.into()),
                                None,
                                kind,
                            ));
                        }
                    }
                }
                "deleted_existing_modal_filter" => {
                    let gj_pt: Point = f.geometry.unwrap().try_into()?;
                    let pt = self.mercator.pt_to_mercator(gj_pt.into());
                    // TODO Better error handling if we don't match
                    let (r, _) = self.closest_point_on_road(pt, None).unwrap();
                    cmds.push(Command::SetModalFilter(r, None));
                }
                "travel_flow" => {
                    let dir = TravelFlow::from_string(get_str_prop(&f, "travel_flow")?)?;
                    let mut linestring: LineString = f.geometry.unwrap().try_into()?;
                    self.mercator.to_mercator_in_place(&mut linestring);
                    let r = self.most_similar_linestring(&linestring);
                    cmds.push(Command::SetTravelFlow(r, dir));
                }
                "main_road" => {
                    let is_main_road = get_bool_prop(&f, "is_main_road")?;
                    let mut linestring: LineString = f.geometry.unwrap().try_into()?;
                    self.mercator.to_mercator_in_place(&mut linestring);
                    let r = self.most_similar_linestring(&linestring);
                    cmds.push(Command::SetMainRoad(r, is_main_road));
                }
                "driving_graph" => {
                    let is_in_driving_graph = get_bool_prop(&f, "is_in_driving_graph")?;
                    let mut linestring: LineString = f.geometry.unwrap().try_into()?;
                    self.mercator.to_mercator_in_place(&mut linestring);
                    let r = self.most_similar_linestring(&linestring);
                    cmds.push(Command::SetDrivingGraph(r, is_in_driving_graph));
                }
                "turn_restriction" => {
                    let bearing1 = get_f64_prop(&f, "bearing1")?;
                    let bearing2 = get_f64_prop(&f, "bearing2")?;
                    let gj_pt: Point = f.geometry.unwrap().try_into()?;
                    let pt = self.mercator.pt_to_mercator(gj_pt.into());
                    let (i, from, to) =
                        self.find_turn_restriction(pt.into(), bearing1, bearing2)?;
                    self.turn_restrictions[i.0].push((from, to));
                }
                "deleted_existing_turn_restriction" => {
                    let bearing1 = get_f64_prop(&f, "bearing1")?;
                    let bearing2 = get_f64_prop(&f, "bearing2")?;
                    let gj_pt: Point = f.geometry.unwrap().try_into()?;
                    let pt = self.mercator.pt_to_mercator(gj_pt.into());
                    let (i, from, to) =
                        self.find_turn_restriction(pt.into(), bearing1, bearing2)?;
                    self.turn_restrictions[i.0].retain(|(a, b)| (*a, *b) != (from, to));
                }
                "boundary" => {
                    let name = get_str_prop(&f, "name")?.to_string();
                    if self.boundaries.contains_key(&name) {
                        bail!("Multiple boundaries named {name} in savefile");
                    }
                    let neighbourhood_definition = NeighbourhoodDefinition::from_feature(f, self)?;
                    let neighbourhood_boundary = NeighbourhoodBoundary::new(
                        neighbourhood_definition,
                        self.context_data.as_ref(),
                    );
                    self.boundaries.insert(name, neighbourhood_boundary);
                }
                "study_area_boundary" => {
                    // TODO Detect if it's close enough to boundary_polygon? Overwrite?
                }
                x => bail!("Unknown kind in savefile: {x}"),
            }
        }

        // Keep the undo stack empty. A user shouldn't be able to undo and clear the whole
        // savefile.
        self.do_edit(Command::Multiple(cmds));
        self.after_edited();

        // finish_loading sets the project_details for the initial load, but if the user switches
        // projects in the same study area, we need to overwrite these.
        let Some(json) = gj.foreign_members.as_ref() else {
            bail!("Savefile is missing project details");
        };
        let details: ProjectDetails =
            serde_json::from_value(serde_json::Value::Object(json.clone()))?;
        self.project_details = Some(details);

        Ok(())
    }

    pub fn router_input_before(&self) -> impl RouterInput + use<'_> {
        struct RouterInputBefore<'a> {
            map: &'a MapModel,
        }
        impl RouterInput for RouterInputBefore<'_> {
            fn roads_iter(&self) -> impl Iterator<Item = &Road> {
                self.map.roads.iter()
            }
            fn closest_road(&self) -> &RTree<GeomWithData<LineString, RoadID>> {
                &self.map.closest_road
            }

            fn get_r(&self, r: RoadID) -> &Road {
                self.map.get_r(r)
            }

            fn get_i(&self, i: IntersectionID) -> &Intersection {
                self.map.get_i(i)
            }

            fn modal_filter(&self, r: RoadID) -> Option<&ModalFilter> {
                self.map.original_modal_filters.get(&r)
            }

            fn is_in_driving_graph(&self, _r: RoadID) -> bool {
                true
            }

            fn travel_flow(&self, r: RoadID) -> TravelFlow {
                let road = self.get_r(r);
                TravelFlow::from_osm(&road.tags)
            }

            fn diagonal_filter(&self, _i: IntersectionID) -> Option<&DiagonalFilter> {
                // We don't import pre-existing diagonal filters from OSM
                // As there isn't a well known tagging / topological structure that we can easily identify.
                None
            }

            fn turn_restrictions(&self, i: IntersectionID) -> &Vec<(RoadID, RoadID)> {
                &self.map.original_turn_restrictions[i.0]
            }
        }

        RouterInputBefore { map: self }
    }

    pub fn router_input_comparison(&self) -> impl RouterInput + use<'_> {
        struct RouterInputComparison<'a> {
            map: &'a MapModel,
            configuration: Option<&'a ComparisonConfiguration>,
        }
        impl RouterInput for RouterInputComparison<'_> {
            fn roads_iter(&self) -> impl Iterator<Item = &Road> {
                self.map.roads.iter()
            }

            fn closest_road(&self) -> &RTree<GeomWithData<LineString, RoadID>> {
                &self.map.closest_road
            }

            fn get_r(&self, r: RoadID) -> &Road {
                self.map.get_r(r)
            }

            fn get_i(&self, i: IntersectionID) -> &Intersection {
                self.map.get_i(i)
            }

            fn modal_filter(&self, r: RoadID) -> Option<&ModalFilter> {
                if let Some(configuration) = self.configuration {
                    configuration.modal_filters.get(&r)
                } else {
                    self.map.original_modal_filters.get(&r)
                }
            }

            fn is_in_driving_graph(&self, r: RoadID) -> bool {
                self.configuration
                    .map(|configuration| configuration.is_in_driving_graph[&r])
                    .unwrap_or(true)
            }

            fn travel_flow(&self, r: RoadID) -> TravelFlow {
                self.configuration
                    .map(|configuration| configuration.travel_flows[&r])
                    .unwrap_or_else(|| TravelFlow::from_osm(&self.map.get_r(r).tags))
            }

            fn diagonal_filter(&self, i: IntersectionID) -> Option<&DiagonalFilter> {
                self.configuration
                    .and_then(|configuration| configuration.diagonal_filters.get(&i))
            }

            fn turn_restrictions(&self, i: IntersectionID) -> &Vec<(RoadID, RoadID)> {
                if let Some(configuration) = self.configuration {
                    &configuration.turn_restrictions[i.0]
                } else {
                    &self.map.original_turn_restrictions[i.0]
                }
            }
        }

        RouterInputComparison {
            map: self,
            configuration: self.comparison_configuration.as_ref(),
        }
    }

    pub fn router_input_after(&self) -> impl RouterInput + use<'_> {
        struct RouterInputAfter<'a> {
            map: &'a MapModel,
        }
        impl RouterInput for RouterInputAfter<'_> {
            fn roads_iter(&self) -> impl Iterator<Item = &Road> {
                self.map.roads.iter()
            }
            fn closest_road(&self) -> &RTree<GeomWithData<LineString, RoadID>> {
                &self.map.closest_road
            }

            fn get_r(&self, r: RoadID) -> &Road {
                self.map.get_r(r)
            }

            fn get_i(&self, i: IntersectionID) -> &Intersection {
                self.map.get_i(i)
            }

            fn modal_filter(&self, r: RoadID) -> Option<&ModalFilter> {
                self.map.modal_filters.get(&r)
            }

            fn is_in_driving_graph(&self, r: RoadID) -> bool {
                self.map.is_in_driving_graph[&r]
            }

            fn travel_flow(&self, r: RoadID) -> TravelFlow {
                self.map.travel_flows[&r]
            }

            fn diagonal_filter(&self, i: IntersectionID) -> Option<&DiagonalFilter> {
                self.map.diagonal_filters.get(&i)
            }

            fn turn_restrictions(&self, i: IntersectionID) -> &Vec<(RoadID, RoadID)> {
                &self.map.turn_restrictions[i.0]
            }
        }
        RouterInputAfter { map: self }
    }

    // Lazily builds the router if needed.
    pub fn rebuild_router(&mut self, main_road_penalty: f64) {
        if self
            .router_before_with_penalty
            .as_ref()
            .map(|r| r.main_road_penalty != main_road_penalty)
            .unwrap_or(true)
        {
            let router_before_with_penalty = if self.comparison_configuration.is_none()
                && self.router_before.main_road_penalty == main_road_penalty
            {
                self.router_before.clone()
            } else {
                Router::new(&self.router_input_comparison(), main_road_penalty)
            };
            self.router_before_with_penalty = Some(router_before_with_penalty);
        }

        if self
            .router_after
            .as_ref()
            .map(|r| r.main_road_penalty != main_road_penalty)
            .unwrap_or(true)
        {
            let router_after = Router::new(&self.router_input_after(), main_road_penalty);
            self.router_after = Some(router_after);
        }
    }

    pub fn compare_route(&mut self, pt1: Coord, pt2: Coord, main_road_penalty: f64) -> GeoJson {
        self.rebuild_router(main_road_penalty);

        let router_input_before = self.router_input_comparison();
        let mut features = Vec::new();
        if let Some(route) = self
            .router_before_with_penalty
            .as_ref()
            .unwrap()
            .route_from_points(&router_input_before, pt1, pt2)
        {
            let (distance, time) = route.get_distance_and_time(self);
            let mut f = self.mercator.to_wgs84_gj(&route.to_linestring(self));
            f.set_property("kind", "before");
            f.set_property("distance", distance);
            f.set_property("time", time);
            features.push(f);
        }
        if let Some(route) = self.router_after.as_ref().unwrap().route_from_points(
            &self.router_input_after(),
            pt1,
            pt2,
        ) {
            let (distance, time) = route.get_distance_and_time(self);
            let mut f = self.mercator.to_wgs84_gj(&route.to_linestring(self));
            f.set_property("kind", "after");
            f.set_property("distance", distance);
            f.set_property("time", time);
            features.push(f);
        }
        GeoJson::from(features)
    }

    pub fn impact_to_one_destination(
        &mut self,
        destination: Coord,
        roads: Vec<RoadID>,
        direction: ImpactDirection,
    ) -> FeatureCollection {
        self.rebuild_router(1.0);

        let router_input_before = self.router_input_comparison();
        let router_input_after = self.router_input_after();

        let mut features = Vec::new();
        let mut highest_time_ratio: f64 = 1.0;
        for r in roads {
            let road = self.get_r(r);
            let pt1 = road
                .linestring
                .point_at_ratio_from_start(&Euclidean, 0.5)
                .unwrap()
                .into();
            let outbound = if matches!(direction, ImpactDirection::Outbound | ImpactDirection::Both)
            {
                self.route_comparison(&router_input_before, &router_input_after, pt1, destination)
            } else {
                None
            };
            let inbound = if matches!(direction, ImpactDirection::Inbound | ImpactDirection::Both) {
                self.route_comparison(&router_input_before, &router_input_after, destination, pt1)
            } else {
                None
            };

            let mut f = self.mercator.to_wgs84_gj(&road.linestring);
            let point = self.mercator.pt_to_wgs84(pt1);
            f.set_property("pt1_x", point.x);
            f.set_property("pt1_y", point.y);
            let outbound_ratio = add_route_comparison_properties(&mut f, "outbound", outbound);
            let inbound_ratio = add_route_comparison_properties(&mut f, "inbound", inbound);

            let time_ratio = match direction {
                ImpactDirection::Outbound => outbound_ratio,
                ImpactDirection::Inbound => inbound_ratio,
                ImpactDirection::Both => outbound_ratio
                    .zip(inbound_ratio)
                    .map(|(outbound, inbound)| (outbound + inbound) / 2.0),
            };
            if let Some(time_ratio) = time_ratio {
                f.set_property("time_ratio", time_ratio);
                highest_time_ratio = highest_time_ratio.max(time_ratio);
            }
            features.push(f);
        }

        FeatureCollection {
            features,
            bbox: None,
            foreign_members: Some(
                serde_json::json!({
                    "highest_time_ratio": highest_time_ratio,
                })
                .as_object()
                .unwrap()
                .clone(),
            ),
        }
    }

    pub fn snap_gateway(
        &self,
        neighbourhood: &Neighbourhood,
        clicked: Coord,
    ) -> Result<GatewayRoadPosition> {
        let boundary = neighbourhood.boundary_polygon();
        let clicked_point = Point::from(clicked);
        if boundary.intersects(&clicked_point) {
            bail!("Place gateways outside the neighborhood boundary");
        }

        let neighborhood_roads: HashSet<_> = neighbourhood.editable_roads().into_iter().collect();
        let search_area = buffer_aabb(AABB::from_point(clicked.into()), 50.0);
        let nearest = self
            .closest_road
            .locate_in_envelope_intersecting(&search_area)
            .filter_map(|entry| {
                let road_id = entry.data;
                if neighborhood_roads.contains(&road_id) || !self.is_in_driving_graph[&road_id] {
                    return None;
                }

                let road = self.get_r(road_id);
                let point = match road.linestring.closest_point(&clicked_point) {
                    Closest::Intersection(point) | Closest::SinglePoint(point) => point,
                    Closest::Indeterminate => return None,
                };
                if boundary.intersects(&point) {
                    return None;
                }
                let distance_m = Euclidean.distance(clicked_point, point);
                let percent_along = road.linestring.line_locate_point(&point)?;
                Some((distance_m, road_id, percent_along, point.0))
            })
            .min_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then_with(|| a.1.cmp(&b.1))
                    .then_with(|| a.2.total_cmp(&b.2))
            })
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "No eligible drivable road was found within 50 meters outside the neighborhood"
                )
            })?;

        let (distance_m, road, percent_along, point) = nearest;
        if distance_m > 50.0 {
            bail!("No eligible drivable road was found within 50 meters outside the neighborhood");
        }

        Ok(GatewayRoadPosition {
            road_id: road.0,
            percent_along,
            center: coord_to_wgs84_array(self, point),
        })
    }

    pub fn calculate_gateway_analysis(
        &mut self,
        neighbourhood: &Neighbourhood,
        gateway_positions: &[GatewayRoadPosition],
    ) -> Result<GatewayAnalysisResult> {
        if gateway_positions.is_empty() {
            bail!("Select at least one gateway");
        }

        let boundary = neighbourhood.boundary_polygon();
        let mut segments = neighbourhood
            .editable_roads()
            .into_iter()
            .filter_map(|road| {
                road_anchor(self, boundary, road).map(|(center, length_m, percent_along)| {
                    GatewayRoadAnchor {
                        road,
                        percent_along,
                        center,
                        length_m,
                    }
                })
            })
            .collect::<Vec<_>>();
        let mut gateways = Vec::with_capacity(gateway_positions.len());
        let mut unique_positions = HashSet::new();
        let neighborhood_roads: HashSet<_> = neighbourhood.editable_roads().into_iter().collect();
        for selected in gateway_positions {
            let road = RoadID(selected.road_id);
            let Some(road_data) = self.roads.get(road.0) else {
                bail!("A selected gateway refers to an unknown road");
            };
            if !selected.percent_along.is_finite()
                || !(0.0..=1.0).contains(&selected.percent_along)
                || neighborhood_roads.contains(&road)
                || !self.is_in_driving_graph[&road]
            {
                bail!("A selected gateway is not an eligible exterior road position");
            }
            if !unique_positions.insert((road.0, selected.percent_along.to_bits())) {
                bail!("A gateway position was selected more than once");
            }

            let point = road_data
                .linestring
                .point_at_ratio_from_start(&Euclidean, selected.percent_along)
                .ok_or_else(|| anyhow::anyhow!("A selected gateway has invalid geometry"))?;
            if boundary.intersects(&point) {
                bail!("A selected gateway is on or inside the neighborhood boundary");
            }
            gateways.push(GatewayRoadAnchor {
                road,
                percent_along: selected.percent_along,
                center: point.into(),
                length_m: 0.0,
            });
        }

        if segments.is_empty() {
            bail!("The selected neighborhood has no measurable street segments");
        }
        if gateways.is_empty() {
            bail!("The selected gateways have no measurable road geometry");
        }

        let sort_by_location = |a: &GatewayRoadAnchor, b: &GatewayRoadAnchor| {
            let a_point = self.mercator.pt_to_wgs84(a.center);
            let b_point = self.mercator.pt_to_wgs84(b.center);
            a_point
                .x
                .total_cmp(&b_point.x)
                .then_with(|| a_point.y.total_cmp(&b_point.y))
                .then_with(|| {
                    compare_line_strings(
                        &self.get_r(a.road).linestring,
                        &self.get_r(b.road).linestring,
                    )
                })
                .then_with(|| a.percent_along.total_cmp(&b.percent_along))
        };
        segments.sort_by(sort_by_location);

        let segment_ids: HashMap<_, _> = segments
            .iter()
            .enumerate()
            .map(|(idx, anchor)| (anchor.road, format!("S{}", idx + 1)))
            .collect();
        let gateway_ids: Vec<_> = gateways
            .iter()
            .enumerate()
            .map(|(idx, _)| format!("X{}", idx + 1))
            .collect();

        self.rebuild_router(1.0);
        let router_before = self.router_before_with_penalty.as_ref().unwrap();
        let router_after = self.router_after.as_ref().unwrap();
        let router_input_before = self.router_input_comparison();
        let router_input_after = self.router_input_after();

        let mut pairs = Vec::with_capacity(segments.len() * gateways.len());
        for segment in &segments {
            for (gateway_idx, gateway) in gateways.iter().enumerate() {
                let outbound = gateway_direction_comparison(
                    route_metrics(
                        router_before,
                        &router_input_before,
                        Position {
                            road: segment.road,
                            percent_along: segment.percent_along,
                        },
                        Position {
                            road: gateway.road,
                            percent_along: gateway.percent_along,
                        },
                        self,
                    ),
                    route_metrics(
                        router_after,
                        &router_input_after,
                        Position {
                            road: segment.road,
                            percent_along: segment.percent_along,
                        },
                        Position {
                            road: gateway.road,
                            percent_along: gateway.percent_along,
                        },
                        self,
                    ),
                );
                let inbound = gateway_direction_comparison(
                    route_metrics(
                        router_before,
                        &router_input_before,
                        Position {
                            road: gateway.road,
                            percent_along: gateway.percent_along,
                        },
                        Position {
                            road: segment.road,
                            percent_along: segment.percent_along,
                        },
                        self,
                    ),
                    route_metrics(
                        router_after,
                        &router_input_after,
                        Position {
                            road: gateway.road,
                            percent_along: gateway.percent_along,
                        },
                        Position {
                            road: segment.road,
                            percent_along: segment.percent_along,
                        },
                        self,
                    ),
                );
                let combined = outbound
                    .delta_distance_m
                    .zip(inbound.delta_distance_m)
                    .map(|(outbound, inbound)| (outbound + inbound) / 2.0);
                let combined_time = outbound
                    .delta_time_s
                    .zip(inbound.delta_time_s)
                    .map(|(outbound, inbound)| (outbound + inbound) / 2.0);

                pairs.push(GatewayPairResult {
                    segment_id: segment_ids[&segment.road].clone(),
                    segment_road: segment.road.0,
                    gateway_id: gateway_ids[gateway_idx].clone(),
                    gateway_road: gateway.road.0,
                    segment_length_m: segment.length_m,
                    outbound,
                    inbound,
                    combined_delta_distance_m: combined,
                    combined_delta_time_s: combined_time,
                });
            }
        }

        let gateway_count = gateways.len();
        let segment_count = segments.len();
        let eligible_pairs = segment_count * gateway_count;
        let total_segment_length: f64 = segments.iter().map(|s| s.length_m).sum();

        let mut segment_summaries = Vec::with_capacity(segment_count);
        for (segment, segment_pairs) in segments.iter().zip(pairs.chunks(gateway_count)) {
            segment_summaries.push(GatewaySegmentSummary {
                segment_id: segment_ids[&segment.road].clone(),
                segment_road: segment.road.0,
                center: coord_to_wgs84_array(self, segment.center),
                length_m: segment.length_m,
                outbound: aggregate_gateway_values(
                    segment_pairs.iter().map(|pair| {
                        (
                            pair.outbound
                                .delta_distance_m
                                .zip(pair.outbound.delta_time_s),
                            segment.length_m,
                        )
                    }),
                    gateway_count,
                    segment.length_m * gateway_count as f64,
                ),
                inbound: aggregate_gateway_values(
                    segment_pairs.iter().map(|pair| {
                        (
                            pair.inbound.delta_distance_m.zip(pair.inbound.delta_time_s),
                            segment.length_m,
                        )
                    }),
                    gateway_count,
                    segment.length_m * gateway_count as f64,
                ),
                combined: aggregate_gateway_values(
                    segment_pairs.iter().map(|pair| {
                        (
                            pair.combined_delta_distance_m
                                .zip(pair.combined_delta_time_s),
                            segment.length_m,
                        )
                    }),
                    gateway_count,
                    segment.length_m * gateway_count as f64,
                ),
            });
        }

        let segment_lengths: HashMap<_, _> = segments
            .iter()
            .map(|segment| (segment.road.0, segment.length_m))
            .collect();
        let mut pairs_by_gateway = HashMap::<String, Vec<&GatewayPairResult>>::new();
        for pair in &pairs {
            pairs_by_gateway
                .entry(pair.gateway_id.clone())
                .or_default()
                .push(pair);
        }
        let mut gateway_summaries = Vec::with_capacity(gateway_count);
        for (gateway_idx, gateway) in gateways.iter().enumerate() {
            let gateway_id = &gateway_ids[gateway_idx];
            let gateway_pairs = &pairs_by_gateway[gateway_id];
            gateway_summaries.push(GatewayRoadSummary {
                gateway_id: gateway_id.clone(),
                gateway_road: gateway.road.0,
                center: coord_to_wgs84_array(self, gateway.center),
                outbound: aggregate_gateway_values(
                    gateway_pairs.iter().map(|pair| {
                        (
                            pair.outbound
                                .delta_distance_m
                                .zip(pair.outbound.delta_time_s),
                            segment_lengths[&pair.segment_road],
                        )
                    }),
                    segment_count,
                    total_segment_length,
                ),
                inbound: aggregate_gateway_values(
                    gateway_pairs.iter().map(|pair| {
                        (
                            pair.inbound.delta_distance_m.zip(pair.inbound.delta_time_s),
                            segment_lengths[&pair.segment_road],
                        )
                    }),
                    segment_count,
                    total_segment_length,
                ),
                combined: aggregate_gateway_values(
                    gateway_pairs.iter().map(|pair| {
                        (
                            pair.combined_delta_distance_m
                                .zip(pair.combined_delta_time_s),
                            segment_lengths[&pair.segment_road],
                        )
                    }),
                    segment_count,
                    total_segment_length,
                ),
            });
        }

        let mut outbound_status_counts = GatewayStatusCounts::default();
        let mut inbound_status_counts = GatewayStatusCounts::default();
        for pair in &pairs {
            outbound_status_counts.add(pair.outbound.status);
            inbound_status_counts.add(pair.inbound.status);
        }

        let eligible_weight = total_segment_length * gateway_count as f64;
        let outbound_comparable_pairs = pairs
            .iter()
            .filter(|pair| pair.outbound.delta_distance_m.is_some())
            .count();
        let inbound_comparable_pairs = pairs
            .iter()
            .filter(|pair| pair.inbound.delta_distance_m.is_some())
            .count();
        let combined_comparable_pairs = pairs
            .iter()
            .filter(|pair| pair.combined_delta_distance_m.is_some())
            .count();
        let summary_samples = |get_aggregate: fn(&GatewaySegmentSummary) -> &GatewayAggregate| {
            segment_summaries.iter().map(move |segment| {
                let aggregate = get_aggregate(segment);
                (
                    aggregate
                        .mean_delta_distance_m
                        .zip(aggregate.mean_delta_time_s),
                    segment.length_m,
                )
            })
        };
        let summary = GatewayAnalysisSummary {
            outbound: aggregate_gateway_values_with_coverage(
                summary_samples(|segment| &segment.outbound),
                outbound_comparable_pairs,
                eligible_pairs,
                segment_summaries
                    .iter()
                    .map(|segment| segment.length_m * segment.outbound.comparable_pairs as f64)
                    .sum(),
                eligible_weight,
            ),
            inbound: aggregate_gateway_values_with_coverage(
                summary_samples(|segment| &segment.inbound),
                inbound_comparable_pairs,
                eligible_pairs,
                segment_summaries
                    .iter()
                    .map(|segment| segment.length_m * segment.inbound.comparable_pairs as f64)
                    .sum(),
                eligible_weight,
            ),
            combined: aggregate_gateway_values_with_coverage(
                summary_samples(|segment| &segment.combined),
                combined_comparable_pairs,
                eligible_pairs,
                segment_summaries
                    .iter()
                    .map(|segment| segment.length_m * segment.combined.comparable_pairs as f64)
                    .sum(),
                eligible_weight,
            ),
            outbound_status_counts,
            inbound_status_counts,
        };

        Ok(GatewayAnalysisResult {
            segments: segment_summaries,
            gateways: gateway_summaries,
            pairs,
            summary,
        })
    }

    fn route_comparison(
        &self,
        router_input_before: &impl RouterInput,
        router_input_after: &impl RouterInput,
        start: Coord,
        end: Coord,
    ) -> Option<(f64, f64, f64, f64)> {
        let before = self
            .router_before_with_penalty
            .as_ref()
            .unwrap()
            .route_from_points(router_input_before, start, end)?;
        let after = self.router_after.as_ref().unwrap().route_from_points(
            router_input_after,
            start,
            end,
        )?;
        let (distance_before, time_before) = before.get_distance_and_time(self);
        let (distance_after, time_after) = after.get_distance_and_time(self);
        Some((distance_before, time_before, distance_after, time_after))
    }

    /// Return a polygon covering the world, minus a hole for the study area boundary, in WGS84
    pub fn invert_study_area_boundary(&self) -> Polygon {
        invert_multi_polygon(self.boundary_wgs84.clone())
    }

    /// What're the names of bus routes along a road?
    pub fn get_bus_routes_on_road(&self, r: RoadID) -> Option<&Vec<String>> {
        let way = self.get_r(r).way;
        self.bus_routes_on_roads.get(&way)
    }

    /// Find the shortest Road going from `i1` to `i2` or vice versa. When there are multiple roads
    /// between the intersections, return the shortest.
    fn find_road_between(&self, i1: IntersectionID, i2: IntersectionID) -> Option<&Road> {
        if i1 == i2 {
            return None;
        }

        let mut candidates = Vec::new();
        for r in &self.get_i(i1).roads {
            let road = self.get_r(*r);
            if road.src_i == i2 || road.dst_i == i2 {
                candidates.push(road);
            }
        }
        candidates
            .into_iter()
            .min_by_key(|road| (Euclidean.length(&road.linestring) * 1000.0) as usize)
    }
}

impl Road {
    // How long does it take for a car following the speed limit to cross this road?
    pub fn cost_seconds(&self) -> f64 {
        let meters = Euclidean.length(&self.linestring);
        let meters_per_second = self.speed_mph * 0.44704;
        meters / meters_per_second
    }

    pub fn to_gj(&self, mercator: &Mercator) -> Feature {
        let mut f = mercator.to_wgs84_gj(&self.linestring);
        f.set_property("id", self.id.0);
        f.set_property("speed_mph", self.speed_mph);
        // TODO Debug only, reconsider
        f.set_property("way", self.way.to_string());
        for (k, v) in &self.tags.0 {
            f.set_property(k, v.to_string());
        }
        f
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModalFilter {
    pub kind: FilterKind,
    pub percent_along: f64,
}

/// A DiagonalFilter is placed at a 4-way intersection, and prevents traffic from going "straight"
/// through the intersection. Traffic must turn.
///
/// The DiagonalFilter can be placed in one of two rotations to determine which way traffic is forced
/// to turn.
///
/// Note: When all the roads at the intersection are 1-way roads, there is only one reasonable
/// orientation for the diagonal filter, the other orientation would effectively block the intersection.
/// We could choose to enforce "reasonable" filtering in the UI, or keep the interface consistent
/// and leave it up to the user to manually ensure the filter is orientated reasonably.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiagonalFilter {
    /// Travel within these roads are allowed, but not to the other group.
    pub group_a: Vec<RoadID>,
    /// Travel within these roads are allowed, but not to the other group.
    pub group_b: Vec<RoadID>,
    /// The topological orientation of the filter - it determines how `intersection.roads` are split
    /// into `group_a` and `group_b`.
    pub is_rotated: bool,
    /// How many degrees to rotate a vertical line to split `group_a` from `group_b`
    pub angle: f32,
}

impl DiagonalFilter {
    /// Precondition: Intersection must be a 4-way intersection
    fn new(intersection: &Intersection, is_rotated: bool, map_model: &MapModel) -> DiagonalFilter {
        debug_assert_eq!(
            intersection.roads.len(),
            4,
            "diagonal filters only support 4-way intersections"
        );

        let split_offset = if is_rotated { 1 } else { 0 };

        let group_a: Vec<RoadID> = (0..2)
            .map(|offset| intersection.roads[(offset + split_offset) % intersection.roads.len()])
            .collect();

        let group_b: Vec<RoadID> = (2..4)
            .map(|offset| intersection.roads[(offset + split_offset) % intersection.roads.len()])
            .collect();

        let angle = {
            let road_a = if is_rotated {
                map_model.get_r(group_a[0])
            } else {
                map_model.get_r(group_a[1])
            };
            let road_b0 = map_model.get_r(group_b[0]);
            let road_b1 = map_model.get_r(group_b[1]);

            let bearing_a0 = bearing_from_endpoint(intersection.point, &road_a.linestring);
            let bearing_b0 = bearing_from_endpoint(intersection.point, &road_b0.linestring);
            let bearing_b1 = bearing_from_endpoint(intersection.point, &road_b1.linestring);

            let angle_b0 = angle_between_bearings(bearing_a0, bearing_b0);
            let angle_b1 = angle_between_bearings(bearing_a0, bearing_b1);

            // Split the acute angle, since the obtuse angle has more tolerance
            let split = if angle_b0 < angle_b1 {
                split_bearing(bearing_a0, bearing_b0) as f32
            } else {
                split_bearing(bearing_a0, bearing_b1) as f32
            };

            split
        };
        DiagonalFilter {
            group_a,
            group_b,
            is_rotated,
            angle,
        }
    }
}

#[cfg(test)]
mod gateway_analysis_tests {
    use super::*;
    use crate::osm_tests::load_osm_xml;

    #[test]
    fn gateway_comparison_classifies_missing_routes_and_keeps_signed_deltas() {
        let metrics = |distance_m, time_s| GatewayRouteMetrics { distance_m, time_s };

        let comparable =
            gateway_direction_comparison(Some(metrics(100.0, 20.0)), Some(metrics(80.0, 15.0)));
        assert!(matches!(comparable.status, GatewayRouteStatus::Comparable));
        assert_eq!(comparable.delta_distance_m, Some(-20.0));
        assert_eq!(comparable.delta_time_s, Some(-5.0));

        let became_unreachable = gateway_direction_comparison(Some(metrics(100.0, 20.0)), None);
        assert!(matches!(
            became_unreachable.status,
            GatewayRouteStatus::BecameUnreachable
        ));
        assert_eq!(became_unreachable.delta_time_s, None);

        let became_reachable = gateway_direction_comparison(None, Some(metrics(80.0, 15.0)));
        assert!(matches!(
            became_reachable.status,
            GatewayRouteStatus::BecameReachable
        ));
        assert_eq!(became_reachable.delta_time_s, None);

        let unreachable = gateway_direction_comparison(None, None);
        assert!(matches!(
            unreachable.status,
            GatewayRouteStatus::UnreachableInBoth
        ));
    }

    #[test]
    fn gateway_aggregation_weights_segment_samples_and_reports_coverage() {
        let aggregate = aggregate_gateway_values(
            [
                (Some((10.0, 20.0)), 100.0),
                (Some((-2.0, 4.0)), 300.0),
                (None, 200.0),
            ],
            3,
            600.0,
        );

        assert_eq!(aggregate.mean_delta_distance_m, Some(1.0));
        assert_eq!(aggregate.mean_delta_time_s, Some(8.0));
        assert_eq!(aggregate.comparable_pairs, 2);
        assert_eq!(aggregate.eligible_pairs, 3);
        assert_eq!(aggregate.pair_coverage, Some(2.0 / 3.0));
        assert_eq!(aggregate.length_weighted_coverage, Some(2.0 / 3.0));
    }

    #[test]
    fn gateway_analysis_uses_external_road_positions_and_directed_routes() {
        let mut map = load_osm_xml("two_crossing_one_ways");
        let segment = RoadID(0);
        let gateway = RoadID(3);
        let segment_line = &map.get_r(segment).linestring;
        let gateway_line = &map.get_r(gateway).linestring;
        let polygon = {
            let mut min_x = segment_line.0[0].x;
            let mut min_y = segment_line.0[0].y;
            let mut max_x = segment_line.0[0].x;
            let mut max_y = segment_line.0[0].y;
            for coord in &segment_line.0 {
                min_x = min_x.min(coord.x);
                min_y = min_y.min(coord.y);
                max_x = max_x.max(coord.x);
                max_y = max_y.max(coord.y);
            }
            let margin = 5.0;
            Polygon::new(
                LineString::from(vec![
                    Coord {
                        x: min_x - margin,
                        y: min_y - margin,
                    },
                    Coord {
                        x: max_x + margin,
                        y: min_y - margin,
                    },
                    Coord {
                        x: max_x + margin,
                        y: max_y + margin,
                    },
                    Coord {
                        x: min_x - margin,
                        y: max_y + margin,
                    },
                    Coord {
                        x: min_x - margin,
                        y: min_y - margin,
                    },
                ]),
                vec![],
            )
        };
        let neighbourhood = Neighbourhood {
            interior_roads: BTreeSet::from([segment]),
            main_roads: BTreeSet::new(),
            editable_intersections: BTreeSet::new(),
            border_intersections: BTreeSet::new(),
            boundary: NeighbourhoodBoundary::new(
                NeighbourhoodDefinition {
                    geometry: polygon,
                    name: "test".to_string(),
                    waypoints: None,
                },
                None,
            ),
            derived: None,
        };

        let gateway_point = gateway_line
            .point_at_ratio_from_start(&Euclidean, 0.5)
            .unwrap();
        let selected_gateway = map
            .snap_gateway(&neighbourhood, gateway_point.into())
            .unwrap();
        assert_eq!(selected_gateway.road_id, gateway.0);
        assert!(map
            .snap_gateway(
                &neighbourhood,
                segment_line
                    .point_at_ratio_from_start(&Euclidean, 0.5)
                    .unwrap()
                    .into()
            )
            .is_err());

        let second_gateway = GatewayRoadPosition {
            road_id: gateway.0,
            percent_along: 0.75,
            center: coord_to_wgs84_array(
                &map,
                gateway_line
                    .point_at_ratio_from_start(&Euclidean, 0.75)
                    .unwrap()
                    .into(),
            ),
        };
        let result = map
            .calculate_gateway_analysis(&neighbourhood, &[selected_gateway, second_gateway])
            .unwrap();
        let road_zero = result
            .pairs
            .iter()
            .find(|pair| pair.gateway_id == "X1")
            .unwrap();
        assert_eq!(result.pairs.len(), 2);
        assert_eq!(result.gateways.len(), 2);
        assert_ne!(result.gateways[0].center, result.gateways[1].center);
        assert!(matches!(
            road_zero.outbound.status,
            GatewayRouteStatus::Comparable
        ));
        assert!(matches!(
            road_zero.inbound.status,
            GatewayRouteStatus::UnreachableInBoth
        ));
        assert_eq!(road_zero.combined_delta_time_s, None);

        map.is_in_driving_graph.insert(gateway, false);
        assert!(map
            .snap_gateway(&neighbourhood, gateway_point.into())
            .is_err());
        assert!(map
            .calculate_gateway_analysis(&neighbourhood, &[selected_gateway])
            .is_err());
    }
}

impl DiagonalFilter {
    // `movement`: (from, to)
    pub fn allows_movement(&self, movement: &(RoadID, RoadID)) -> bool {
        let (from, to) = movement;

        debug_assert!(self.group_a.contains(from) || self.group_b.contains(from));
        debug_assert!(self.group_a.contains(to) || self.group_b.contains(to));

        (self.group_a.contains(from) && self.group_a.contains(to))
            || (self.group_b.contains(from) && self.group_b.contains(to))
    }
}

impl From<&DiagonalFilter> for JsonValue {
    fn from(value: &DiagonalFilter) -> Self {
        serde_json::to_value(value).expect("valid JSON fields")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum FilterKind {
    WalkCycleOnly,
    NoEntry,
    BusGate,
    SchoolStreet,
    DiagonalFilter,
}

// TODO strum?
impl FilterKind {
    pub fn to_string(self) -> &'static str {
        match self {
            Self::WalkCycleOnly => "walk_cycle_only",
            Self::NoEntry => "no_entry",
            Self::BusGate => "bus_gate",
            Self::SchoolStreet => "school_street",
            Self::DiagonalFilter => "diagonal_filter",
        }
    }

    pub fn from_string(x: &str) -> Result<Self> {
        match x {
            "walk_cycle_only" => Ok(Self::WalkCycleOnly),
            "no_entry" => Ok(Self::NoEntry),
            "bus_gate" => Ok(Self::BusGate),
            "school_street" => Ok(Self::SchoolStreet),
            "diagonal_filter" => Ok(Self::DiagonalFilter),
            _ => bail!("Invalid FilterKind: {x}"),
        }
    }
}

#[derive(Clone, Debug, Copy, PartialEq, PartialOrd, Ord, Eq, Serialize, Deserialize)]
pub enum TravelFlow {
    BothWays,
    OneWay(Direction),
}
impl TravelFlow {
    pub const FORWARDS: TravelFlow = TravelFlow::OneWay(Direction::Forwards);
    pub const BACKWARDS: TravelFlow = TravelFlow::OneWay(Direction::Backwards);

    pub fn flows_forwards(self) -> bool {
        matches!(self, TravelFlow::FORWARDS | TravelFlow::BothWays)
    }
    pub fn flows_backwards(self) -> bool {
        matches!(self, TravelFlow::BACKWARDS | TravelFlow::BothWays)
    }
}

#[derive(Clone, Debug, Copy, PartialEq, PartialOrd, Ord, Eq, Serialize, Deserialize)]
pub enum Direction {
    Forwards,
    Backwards,
}

impl Direction {
    pub fn forwards(forwards: bool) -> Self {
        if forwards {
            Self::Forwards
        } else {
            Self::Backwards
        }
    }
}

impl TravelFlow {
    pub fn from_osm(tags: &Tags) -> Self {
        // TODO Improve this
        if tags.is("oneway", "yes") {
            Self::FORWARDS
        } else if tags.is("oneway", "-1") {
            Self::BACKWARDS
        } else {
            // https://wiki.openstreetmap.org/wiki/Key:oneway#Implied_oneway_restriction
            if tags.is("highway", "motorway") || tags.is("junction", "roundabout") {
                return Self::FORWARDS;
            }

            Self::BothWays
        }
    }

    pub fn to_string(self) -> &'static str {
        match self {
            Self::FORWARDS => "forwards",
            Self::BACKWARDS => "backwards",
            Self::BothWays => "both",
        }
    }

    pub fn from_string(x: &str) -> Result<Self> {
        match x {
            "forwards" => Ok(Self::FORWARDS),
            "backwards" => Ok(Self::BACKWARDS),
            "both" => Ok(Self::BothWays),
            _ => bail!("Invalid Direction: {x}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    SetModalFilter(RoadID, Option<ModalFilter>),
    SetDiagonalFilter(IntersectionID, Option<DiagonalFilter>),
    SetTravelFlow(RoadID, TravelFlow),
    SetMainRoad(RoadID, bool),
    SetDrivingGraph(RoadID, bool),
    SetTurnRestrictions(IntersectionID, Vec<(RoadID, RoadID)>),
    Multiple(Vec<Command>),
}

fn get_str_prop<'a>(f: &'a Feature, key: &str) -> Result<&'a str> {
    let Some(value) = f.property(key) else {
        bail!("Feature doesn't have a {key} property");
    };
    let Some(string) = value.as_str() else {
        bail!("Feature's {key} property isn't a string");
    };
    Ok(string)
}

fn get_f64_prop<'a>(f: &'a Feature, key: &str) -> Result<f64> {
    let Some(value) = f.property(key) else {
        bail!("Feature doesn't have a {key} property");
    };
    let Some(n) = value.as_f64() else {
        bail!("Feature's {key} property isn't a f64");
    };
    Ok(n)
}

fn get_bool_prop<'a>(f: &'a Feature, key: &str) -> Result<bool> {
    let Some(value) = f.property(key) else {
        bail!("Feature doesn't have a {key} property");
    };
    let Some(x) = value.as_bool() else {
        bail!("Feature's {key} property isn't a boolean");
    };
    Ok(x)
}

/// A position along a road
#[derive(Clone, Debug, Copy, PartialEq)]
pub struct Position {
    pub road: RoadID,
    pub percent_along: f64,
}
