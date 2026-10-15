use super::*;
use crate::network::traffic_color;

impl Graph {
    pub(super) fn draw_traffic(
        &self,
        ui: &egui::Ui,
        p: &egui::Painter,
        t: &Topology,
        scene: &Scene,
        view: View,
    ) {
        if self.traffic.is_empty() {
            return;
        }
        let colors = Palette::of(ui);
        let time = ui.input(|i| i.time) as f32;
        let mut drawn = 0;
        for pulse in &self.traffic {
            let f = &pulse.flow;
            let Some(network) = t
                .nodes
                .iter()
                .find(|n| is_network(n.kind) && n.name == f.network)
            else {
                continue;
            };
            if self.focused.as_ref().is_some_and(|id| id != &network.id) {
                continue;
            }
            let route = |vm: Option<&str>| -> Option<Vec<Pos2>> {
                let vm = vm?;
                let node = t
                    .nodes
                    .iter()
                    .find(|n| n.kind == NodeKind::Machine && n.name == vm)?;
                let mut edges = t.edges.iter().filter(|e| {
                    e.kind == EdgeKind::Nic
                        && e.from == node.id
                        && e.to == network.id
                        && self.edge_visible(e, t)
                });
                let edge = edges.next()?;
                // Without a unique declared NIC, do not invent an attachment.
                if edges.next().is_some() {
                    return None;
                }
                if self.focused.is_some() {
                    let port = scene.ports.iter().find(|port| port.edge == edge.id)?;
                    let band = scene.bands.get(&network.id)?;
                    let start = port.rect.center_bottom();
                    Some(vec![start, pos2(start.x, band.bottom() - 14.)])
                } else {
                    scene.nic_path(edge).map(|points| points.to_vec())
                }
            };
            let source = route(f.source.vm.as_deref());
            let destination = route(f.destination.vm.as_deref());
            let mut path = match (source, destination) {
                (Some(mut a), Some(b)) => {
                    a.extend(b.into_iter().rev());
                    a
                }
                (Some(a), None) => a,
                (None, Some(b)) => b.into_iter().rev().collect(),
                _ => continue,
            };
            for point in &mut path {
                *point = view.point(*point);
            }
            let opacity = (1. - pulse.age / 2.).clamp(0., 1.);
            let color = traffic_color(colors, &f.network, f.vni).gamma_multiply(opacity);
            p.add(egui::Shape::line(
                path.clone(),
                Stroke::new(3., color.gamma_multiply(0.25)),
            ));
            let count = (1 + (f.packets as f32).log2() as usize).min(4);
            for i in 0..count {
                let phase = (time * 0.75 + i as f32 / count as f32 + f.id as f32 * 0.17).fract();
                if let Some((point, direction)) = along(&path, phase) {
                    let normal = vec2(-direction.y, direction.x);
                    p.add(egui::Shape::convex_polygon(
                        vec![
                            point + direction * 5.,
                            point - direction * 4. + normal * 3.,
                            point - direction * 4. - normal * 3.,
                        ],
                        color,
                        Stroke::NONE,
                    ));
                }
            }
            drawn += 1;
        }
        if drawn > 0 {
            p.text(
                p.clip_rect().left_top() + vec2(12., 12.),
                Align2::LEFT_TOP,
                "Observed traffic · arrows show direction · color follows VNI / network",
                FontId::proportional(11.),
                colors.muted,
            );
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(33));
        }
    }
}

fn along(points: &[Pos2], fraction: f32) -> Option<(Pos2, Vec2)> {
    let total: f32 = points.windows(2).map(|p| p[0].distance(p[1])).sum();
    if total <= f32::EPSILON {
        return None;
    }
    let mut distance = fraction.clamp(0., 1.) * total;
    for pair in points.windows(2) {
        let length = pair[0].distance(pair[1]);
        if length > f32::EPSILON && distance <= length {
            return Some((
                pair[0].lerp(pair[1], distance / length),
                (pair[1] - pair[0]) / length,
            ));
        }
        distance -= length;
    }
    None
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn particles_follow_bends_and_ignore_zero_length_segments() {
        let points = [pos2(0., 0.), pos2(0., 0.), pos2(10., 0.), pos2(10., 30.)];
        let (point, direction) = along(&points, 0.5).unwrap();
        assert_eq!(point, pos2(10., 10.));
        assert_eq!(direction, vec2(0., 1.));
        assert!(along(&points[..2], 0.5).is_none());
    }
}
