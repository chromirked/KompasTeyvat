use kt_core::multimap::WaypointEntry;
use kt_net::public_pins::PublicPin;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct RouteStop {
    pub pin_id: String,
    pub lat: f64,
    pub lng: f64,
    pub label_id: i32,
    pub is_underground: bool,
    pub done: bool,
}

#[derive(Debug, Clone)]
pub struct RouteCluster {
    pub anchor_x: f64,
    pub anchor_y: f64,
    pub anchor_name: String,
    pub anchor_underground: bool,
    pub stops: Vec<RouteStop>,
}

impl RouteCluster {
    pub fn remaining_count(&self) -> usize {
        self.stops.iter().filter(|s| !s.done).count()
    }
}

#[derive(Debug, Clone)]
pub struct FarmingRoute {
    pub char_name: String,
    pub map_id: i32,
    pub clusters: Vec<RouteCluster>,
    pub active_cluster: usize,
    undo_stack: Vec<(usize, usize)>,
}

fn dist2d(ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    (ax - bx).hypot(ay - by)
}

fn order_cluster_stops(anchor_x: f64, anchor_y: f64, mut stops: Vec<RouteStop>) -> Vec<RouteStop> {
    if stops.len() <= 1 {
        return stops;
    }

    let mut ordered = Vec::with_capacity(stops.len());
    let mut cx = anchor_x;
    let mut cy = anchor_y;
    while !stops.is_empty() {
        let mut best_i = 0usize;
        let mut best_d = f64::INFINITY;
        for (i, s) in stops.iter().enumerate() {
            let d = dist2d(cx, cy, s.lng, s.lat);
            if d < best_d {
                best_d = d;
                best_i = i;
            }
        }
        let chosen = stops.swap_remove(best_i);
        cx = chosen.lng;
        cy = chosen.lat;
        ordered.push(chosen);
    }

    let n = ordered.len();
    if n >= 3 {
        let mut improved = true;
        let mut passes = 0usize;
        while improved && passes < 16 {
            improved = false;
            passes += 1;
            for i in 0..(n - 1) {
                let (px, py) = if i == 0 {
                    (anchor_x, anchor_y)
                } else {
                    (ordered[i - 1].lng, ordered[i - 1].lat)
                };
                for j in (i + 1)..n {
                    let cur_a = dist2d(px, py, ordered[i].lng, ordered[i].lat);
                    let new_a = dist2d(px, py, ordered[j].lng, ordered[j].lat);
                    let (cur_b, new_b) = if j + 1 < n {
                        (
                            dist2d(ordered[j].lng, ordered[j].lat, ordered[j + 1].lng, ordered[j + 1].lat),
                            dist2d(ordered[i].lng, ordered[i].lat, ordered[j + 1].lng, ordered[j + 1].lat),
                        )
                    } else {
                        (0.0, 0.0)
                    };
                    if new_a + new_b + 1e-3 < cur_a + cur_b {
                        ordered[i..=j].reverse();
                        improved = true;
                    }
                }
            }
        }
    }
    ordered
}

impl FarmingRoute {
    pub fn build(
        char_name: String,
        map_id: i32,
        pins: &[&PublicPin],
        waypoints: &[WaypointEntry],
        player_pos: Option<(f64, f64)>,
    ) -> Option<Self> {
        if pins.is_empty() {
            return None;
        }

        let mut clusters: Vec<RouteCluster> = Vec::new();
        if waypoints.is_empty() {
            let (ax, ay) = player_pos.unwrap_or((pins[0].lng, pins[0].lat));
            let stops: Vec<RouteStop> = pins
                .iter()
                .map(|p| RouteStop {
                    pin_id: p.id.clone(),
                    lat: p.lat,
                    lng: p.lng,
                    label_id: p.label_id,
                    is_underground: p.is_underground,
                    done: false,
                })
                .collect();
            clusters.push(RouteCluster {
                anchor_x: ax,
                anchor_y: ay,
                anchor_name: "Klaster 1".to_owned(),
                anchor_underground: false,
                stops: order_cluster_stops(ax, ay, stops),
            });
        } else {
            let mut buckets: HashMap<usize, Vec<RouteStop>> = HashMap::new();
            for p in pins {
                let mut best_wi = 0usize;
                let mut best_cost = f64::INFINITY;
                for (wi, wp) in waypoints.iter().enumerate() {
                    let wp_ug = wp.icon_sign == 1 || wp.point_group.is_some();
                    let floor_pen = if wp_ug == p.is_underground { 0.0 } else { 120.0 };
                    let cost = dist2d(p.lng, p.lat, wp.x_pos, wp.y_pos) + floor_pen;
                    if cost < best_cost {
                        best_cost = cost;
                        best_wi = wi;
                    }
                }
                buckets.entry(best_wi).or_default().push(RouteStop {
                    pin_id: p.id.clone(),
                    lat: p.lat,
                    lng: p.lng,
                    label_id: p.label_id,
                    is_underground: p.is_underground,
                    done: false,
                });
            }

            let mut raw_clusters: Vec<RouteCluster> = buckets
                .into_iter()
                .map(|(wi, stops)| {
                    let wp = &waypoints[wi];
                    let wp_ug = wp.icon_sign == 1 || wp.point_group.is_some();
                    let ordered = order_cluster_stops(wp.x_pos, wp.y_pos, stops);
                    RouteCluster {
                        anchor_x: wp.x_pos,
                        anchor_y: wp.y_pos,
                        anchor_name: String::new(),
                        anchor_underground: wp_ug,
                        stops: ordered,
                    }
                })
                .collect();

            if !raw_clusters.is_empty() {
                let start_idx = if let Some((px, py)) = player_pos {
                    raw_clusters
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| {
                            dist2d(px, py, a.anchor_x, a.anchor_y)
                                .total_cmp(&dist2d(px, py, b.anchor_x, b.anchor_y))
                        })
                        .map_or(0, |(i, _)| i)
                } else {
                    raw_clusters
                        .iter()
                        .enumerate()
                        .max_by_key(|(_, c)| c.stops.len())
                        .map_or(0, |(i, _)| i)
                };

                let first = raw_clusters.swap_remove(start_idx);
                let mut cx = first.anchor_x;
                let mut cy = first.anchor_y;
                clusters.push(first);
                while !raw_clusters.is_empty() {
                    let next_i = raw_clusters
                        .iter()
                        .enumerate()
                        .min_by(|(_, a), (_, b)| {
                            dist2d(cx, cy, a.anchor_x, a.anchor_y)
                                .total_cmp(&dist2d(cx, cy, b.anchor_x, b.anchor_y))
                        })
                        .map_or(0, |(i, _)| i);
                    let chosen = raw_clusters.swap_remove(next_i);
                    cx = chosen.anchor_x;
                    cy = chosen.anchor_y;
                    clusters.push(chosen);
                }
            }

            let total_c = clusters.len();
            for (idx, c) in clusters.iter_mut().enumerate() {
                c.anchor_name = format!("Teleport {}/{}", idx + 1, total_c);
            }
        }

        Some(Self {
            char_name,
            map_id,
            clusters,
            active_cluster: 0,
            undo_stack: Vec::new(),
        })
    }

    pub fn total_stops(&self) -> usize {
        self.clusters.iter().map(|c| c.stops.len()).sum()
    }

    pub fn done_stops(&self) -> usize {
        self.clusters
            .iter()
            .flat_map(|c| c.stops.iter())
            .filter(|s| s.done)
            .count()
    }

    pub fn active_cluster_ref(&self) -> Option<&RouteCluster> {
        self.clusters.get(self.active_cluster)
    }

    pub fn next_undone_in_active(&self) -> Option<(usize, &RouteStop)> {
        let cluster = self.active_cluster_ref()?;
        cluster
            .stops
            .iter()
            .enumerate()
            .find(|(_, s)| !s.done)
            .map(|(i, s)| (i + 1, s))
    }

    pub fn active_stop_number(&self, pin_id: &str) -> Option<u16> {
        let cluster = self.active_cluster_ref()?;
        cluster
            .stops
            .iter()
            .position(|s| s.pin_id == pin_id)
            .map(|i| (i + 1) as u16)
    }

    pub fn mark_pin_done(&mut self, pin_id: &str) -> Option<(usize, usize, bool)> {
        let mut target = None;
        for (ci, c) in self.clusters.iter().enumerate() {
            if let Some(si) = c.stops.iter().position(|s| s.pin_id == pin_id && !s.done) {
                target = Some((ci, si));
                break;
            }
        }
        let (ci, si) = target?;
        self.clusters[ci].stops[si].done = true;
        self.undo_stack.push((ci, si));
        if self.undo_stack.len() > 256 {
            self.undo_stack.remove(0);
        }
        let switched = self.advance_cluster_if_finished();
        Some((ci, si + 1, switched))
    }

    pub fn try_auto_advance(
        &mut self,
        wx: f64,
        wy: f64,
        is_underground: bool,
        radius_m: f64,
    ) -> Option<(String, usize, bool)> {
        let mut best: Option<(usize, usize, f64)> = None;
        for (ci, c) in self.clusters.iter().enumerate() {
            for (si, s) in c.stops.iter().enumerate() {
                if s.done || s.is_underground != is_underground {
                    continue;
                }
                let d = dist2d(wx, wy, s.lng, s.lat);
                if d <= radius_m && best.is_none_or(|(_, _, bd)| d < bd) {
                    best = Some((ci, si, d));
                }
            }
        }
        let (ci, si, _) = best?;
        let pin_id = self.clusters[ci].stops[si].pin_id.clone();
        self.clusters[ci].stops[si].done = true;
        self.undo_stack.push((ci, si));
        if self.undo_stack.len() > 256 {
            self.undo_stack.remove(0);
        }
        if ci != self.active_cluster && self.clusters[ci].remaining_count() > 0 {
            self.active_cluster = ci;
        }
        let switched = self.advance_cluster_if_finished();
        Some((pin_id, si + 1, switched))
    }

    pub fn undo_last(&mut self) -> Option<String> {
        let (ci, si) = self.undo_stack.pop()?;
        let stop = self.clusters.get_mut(ci)?.stops.get_mut(si)?;
        stop.done = false;
        self.active_cluster = ci;
        Some(stop.pin_id.clone())
    }

    pub fn step_cluster(&mut self, delta: isize) -> Option<(usize, usize)> {
        let n = self.clusters.len();
        if n == 0 {
            return None;
        }
        let next = (self.active_cluster as isize + delta).rem_euclid(n as isize) as usize;
        self.active_cluster = next;
        Some((next + 1, n))
    }

    pub fn reset_progress(&mut self) {
        for c in &mut self.clusters {
            for s in &mut c.stops {
                s.done = false;
            }
        }
        self.undo_stack.clear();
        self.active_cluster = 0;
    }

    fn advance_cluster_if_finished(&mut self) -> bool {
        if self.clusters.is_empty() {
            return false;
        }
        if self.clusters[self.active_cluster].remaining_count() > 0 {
            return false;
        }
        let n = self.clusters.len();
        for offset in 1..n {
            let idx = (self.active_cluster + offset) % n;
            if self.clusters[idx].remaining_count() > 0 {
                self.active_cluster = idx;
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_pin(id: &str, lng: f64, lat: f64) -> PublicPin {
        PublicPin {
            id: id.to_owned(),
            map_id: 2,
            label_id: 501,
            lat,
            lng,
            floor_id: None,
            is_underground: false,
            icon_sign: 0,
            z_level: 0,
        }
    }

    fn mk_wp(id: i64, x: f64, y: f64) -> WaypointEntry {
        WaypointEntry {
            id,
            x_pos: x,
            y_pos: y,
            map_id: 2,
            ..Default::default()
        }
    }

    #[test]
    fn clusters_by_teleport_orders_shortest_and_auto_advances() {
        let p1 = mk_pin("a1", 10.0, 0.0);
        let p2 = mk_pin("a2", 30.0, 0.0);
        let p3 = mk_pin("b1", 500.0, 0.0);
        let wps = vec![mk_wp(1, 0.0, 0.0), mk_wp(2, 490.0, 0.0)];

        let mut route = FarmingRoute::build(
            "Furina".into(),
            2,
            &[&p2, &p3, &p1],
            &wps,
            Some((0.0, 0.0)),
        )
        .expect("route");

        assert_eq!(route.clusters.len(), 2);
        assert_eq!(route.clusters[0].stops[0].pin_id, "a1");
        assert_eq!(route.clusters[0].stops[1].pin_id, "a2");
        assert_eq!(route.active_stop_number("a1"), Some(1));
        assert_eq!(route.active_stop_number("a2"), Some(2));

        let hit1 = route.try_auto_advance(12.0, 1.0, false, 14.0).expect("hit a1");
        assert_eq!(hit1, ("a1".to_owned(), 1, false));
        assert_eq!(route.done_stops(), 1);

        let hit2 = route.try_auto_advance(31.0, 0.0, false, 14.0).expect("hit a2");
        assert_eq!(hit2, ("a2".to_owned(), 2, true));
        assert_eq!(route.active_cluster, 1);

        let undone = route.undo_last().expect("undo");
        assert_eq!(undone, "a2");
        assert_eq!(route.active_cluster, 0);
        assert_eq!(route.done_stops(), 1);
    }
}
