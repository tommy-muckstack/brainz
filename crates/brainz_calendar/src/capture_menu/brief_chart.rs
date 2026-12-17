use super::{brief_format::Table, *};
use chrono::{Datelike as _, NaiveDate};
use gpui::{FontWeight, rgb};

const BLUE: u32 = 0x2196f3;
const MUTED: u32 = 0x6b7c85;

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Count,
    Percent,
    Dollars,
}

#[derive(Clone, Copy)]
struct Observation {
    slot: i32,
    value: f64,
}

pub(super) struct Chart {
    unit: Unit,
    year: i32,
    points: Vec<Observation>,
}

#[derive(Default, Clone, Copy)]
struct View {
    data: bool,
    range: usize,
    focus: Option<usize>,
}

fn value(cell: &str) -> Option<(Unit, f64)> {
    let (unit, number) = if let Some(number) = cell.strip_suffix('%') {
        (Unit::Percent, number)
    } else if let Some(number) = cell.strip_prefix('$') {
        (Unit::Dollars, number)
    } else {
        (Unit::Count, cell)
    };
    if number.is_empty()
        || !number
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return None;
    }
    let number = number.parse::<f64>().ok()?;
    (number <= 1e15 && (unit != Unit::Percent || number <= 100.)).then_some((unit, number))
}

impl Chart {
    pub(super) fn parse(table: &Table) -> Option<Self> {
        if !(2..=156).contains(&table.rows.len())
            || !(table.header.len() == 2
                || table.header.len() == 3 && table.header[2].eq_ignore_ascii_case("n"))
            || table.header[1].is_empty()
        {
            return None;
        }
        let year = match table.header[0].to_lowercase().as_str() {
            "month" => 12,
            "week" => 52,
            "stage" | "segment" if table.rows.len() <= 8 => 0,
            _ => return None,
        };
        let unit = value(table.rows.first()?.get(1)?)?.0;
        let mut points = Vec::<Observation>::new();
        let mut labels = HashSet::new();
        for (index, row) in table.rows.iter().enumerate() {
            let label = row.first()?;
            if label.is_empty()
                || !labels.insert(label)
                || row.len() != table.header.len()
                || row.get(2).is_some_and(|n| n.parse::<u64>().is_err())
            {
                return None;
            }
            let (kind, value) = value(row.get(1)?)?;
            if kind != unit {
                return None;
            }
            let slot = match year {
                12 => {
                    let date =
                        NaiveDate::parse_from_str(&format!("{label}-01"), "%Y-%m-%d").ok()?;
                    date.year() * 12 + date.month0() as i32
                }
                52 => {
                    let date = NaiveDate::parse_from_str(label, "%Y-%m-%d").ok()?;
                    let start = NaiveDate::parse_from_str(&table.rows[0][0], "%Y-%m-%d").ok()?;
                    let days = date.signed_duration_since(start).num_days();
                    if days % 7 != 0 {
                        return None;
                    }
                    (days / 7) as i32
                }
                _ => index as i32,
            };
            if points.last().is_some_and(|point| point.slot >= slot) {
                return None;
            }
            points.push(Observation { slot, value });
        }
        Some(Self { unit, year, points })
    }

    fn shift(&self, index: usize, period: i32, table: &Table) -> String {
        let current = self.points[index];
        let Some((position, previous)) = self
            .points
            .iter()
            .enumerate()
            .find(|(_, point)| point.slot == current.slot - period)
        else {
            return "n/a".into();
        };
        let change = current.value - previous.value;
        let label = &table.rows[position][0];
        if self.unit == Unit::Percent {
            format!("{change:+.1} pts vs {label}")
        } else if previous.value > 0. {
            format!("{:+.1}% vs {label}", 100. * change / previous.value)
        } else {
            "n/a".into()
        }
    }

    fn limits(&self, points: &[Observation]) -> (f64, f64) {
        let max = points.iter().map(|point| point.value).fold(0., f64::max);
        if self.unit == Unit::Percent {
            let min = points.iter().map(|point| point.value).fold(100., f64::min);
            let bottom = (((min - 5.) / 10.).floor() * 10.).clamp(0., 80.);
            (
                bottom,
                (((max + 5.) / 10.).ceil() * 10.).clamp(bottom + 20., 100.),
            )
        } else {
            (0., (max * 1.05).ceil().max(1.))
        }
    }

    fn plot(&self, table: &Table, state: Entity<View>, view: View, width: f32) -> AnyElement {
        let last = self.points.len() - 1;
        let end = self.points[last].slot;
        let start = if view.range == 2 || self.year == 0 {
            0
        } else {
            self.points
                .partition_point(|point| point.slot <= end - self.year * (2 + view.range as i32))
        };
        let active = view
            .focus
            .filter(|index| (start..=last).contains(index))
            .unwrap_or(last);
        let row = &table.rows[active];
        let details = if let Some(sample) = row.get(2) {
            format!("{}  ·  n = {sample}", row[0])
        } else {
            row[0].clone()
        };
        let mut content = v_flex().w_full().flex_1().min_h_0().gap_1().child(
            h_flex()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(18.))
                        .child(row[1].clone()),
                )
                .child(div().text_color(rgb(MUTED)).truncate().child(details)),
        );
        if self.year == 0 {
            let max = if self.unit == Unit::Percent {
                100.
            } else {
                self.points
                    .iter()
                    .map(|point| point.value)
                    .fold(0., f64::max)
                    .max(f64::MIN_POSITIVE)
            };
            for (index, point) in self.points.iter().enumerate() {
                let row = &table.rows[index];
                let state = state.clone();
                let label = format!("{} · {}", row[0], row[1]);
                content = content.child(
                    h_flex()
                        .id(("bar", index))
                        .w_full()
                        .gap_2()
                        .h(px(22.))
                        .hover(|row| row.bg(rgb(0xf4f6f7)))
                        .tooltip(ui::Tooltip::text(label))
                        .on_hover(move |hover, window, cx| {
                            if *hover {
                                state.update(cx, |view, _| view.focus = Some(index));
                                window.refresh();
                            }
                        })
                        .child(
                            div()
                                .w(gpui::relative(0.32))
                                .truncate()
                                .child(row[0].clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .h(px(10.))
                                .rounded_sm()
                                .bg(rgb(0xe6e8eb))
                                .child(
                                    div()
                                        .w(gpui::relative((point.value / max) as f32))
                                        .h_full()
                                        .rounded_sm()
                                        .bg(rgb(if index == active { 0x0071e3 } else { BLUE })),
                                ),
                        )
                        .child(div().text_right().child(row[1].clone())),
                );
            }
            return content.into_any_element();
        }
        let period = if self.year == 12 { "MoM" } else { "WoW" };
        let changes = format!(
            "{period} {}   ·   YoY {}",
            self.shift(active, 1, table),
            self.shift(active, self.year, table)
        );
        content = content.child(
            div()
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .truncate()
                .id("changes")
                .tooltip(ui::Tooltip::text(changes.clone()))
                .child(changes),
        );
        let points = &self.points[start..];
        let (low, high) = self.limits(points);
        let left = 54.;
        let span = (width - left - 24.).max(40.);
        let height = 124.;
        let first = self.points[start].slot;
        let x = |slot: i32| left + span * ((slot - first) as f32 / (end - first).max(1) as f32);
        let y = |v: f64| 10. + height * ((high - v) / (high - low)) as f32;
        let mut plot = div()
            .relative()
            .w_full()
            .h(px(162.))
            .text_size(px(11.))
            .text_color(rgb(MUTED));
        let steps = if self.unit == Unit::Percent {
            ((high - low) / 10.) as usize
        } else {
            4
        };
        for index in 0..=steps {
            let tick = low + (high - low) * index as f64 / steps as f64;
            let label = match self.unit {
                Unit::Percent => format!("{tick:.0}%"),
                Unit::Dollars => format!("${tick}"),
                Unit::Count => tick.to_string(),
            };
            plot = plot
                .child(
                    div()
                        .absolute()
                        .top(px(y(tick)))
                        .left(px(left))
                        .w(px(span))
                        .h_px()
                        .bg(rgb(0xe6e8eb)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(y(tick) - 8.))
                        .left_0()
                        .w(px(left - 6.))
                        .text_right()
                        .truncate()
                        .child(label),
                );
        }
        let positions = points
            .iter()
            .map(|point| (x(point.slot), y(point.value), point.slot))
            .collect::<Vec<_>>();
        let line = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let mut path = gpui::PathBuilder::stroke(px(2.));
                let mut previous = None;
                for &(horizontal, vertical, slot) in &positions {
                    let position = bounds.origin + point(px(horizontal), px(vertical));
                    if previous == Some(slot - 1) {
                        path.line_to(position);
                    } else {
                        path.move_to(position);
                    }
                    previous = Some(slot);
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgb(BLUE));
                }
            },
        )
        .absolute()
        .size_full();
        let mut label_end = -100.;
        for (index, observation) in self.points.iter().enumerate().skip(start) {
            let horizontal = x(observation.slot);
            if index == active || points.len() <= 40 || observation.slot % self.year == 0 {
                plot = plot.child(
                    div()
                        .absolute()
                        .left(px(horizontal))
                        .top(px(10.))
                        .w_px()
                        .h(px(height + 4.))
                        .bg(rgb(if index == active { 0x9ca3af } else { 0xf0f3f4 })),
                );
            }
            if horizontal > label_end + 74.
                && (index == start || observation.slot % 3 == 0 || index == last)
            {
                label_end = horizontal;
                plot = plot.child(
                    div()
                        .absolute()
                        .top(px(138.))
                        .left(px((horizontal - 34.).min(width - 72.)))
                        .child(table.rows[index][0].clone()),
                );
            }
        }
        plot = plot.child(line);
        for (index, observation) in self.points.iter().enumerate().skip(start) {
            let horizontal = x(observation.slot);
            let radius = if index == active { 5. } else { 2.5 };
            let hit = state.clone();
            let select = state.clone();
            let half = (span / (end - first).max(1) as f32 / 2.).min(28.);
            let label = format!("{} · {}", table.rows[index][0], table.rows[index][1]);
            plot = plot
                .child(
                    div()
                        .absolute()
                        .left(px(horizontal - radius))
                        .top(px(y(observation.value) - radius))
                        .size(px(radius * 2.))
                        .rounded_full()
                        .bg(rgb(BLUE))
                        .when(index == active, |dot| {
                            dot.border_1().border_color(gpui::white())
                        }),
                )
                .child(
                    div()
                        .id(("point", index))
                        .absolute()
                        .left(px(horizontal - half))
                        .top_0()
                        .h(px(138.))
                        .w(px(2. * half))
                        .cursor_pointer()
                        .tooltip(ui::Tooltip::text(label))
                        .on_hover(move |hover, window, cx| {
                            if *hover {
                                hit.update(cx, |view, _| view.focus = Some(index));
                                window.refresh();
                            }
                        })
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            select.update(cx, |view, _| view.focus = Some(index));
                            window.refresh();
                        }),
                );
        }
        content.child(plot).into_any_element()
    }

    pub(super) fn lines(&self) -> u32 {
        if self.year == 0 {
            (4 + self.points.len()) as u32
        } else {
            11
        }
    }

    pub(super) fn render(
        &self,
        table: &Table,
        grid: AnyElement,
        editor: gpui::EntityId,
        cx: &mut editor::display_map::BlockContext,
    ) -> AnyElement {
        let state = cx.window.use_keyed_state(
            SharedString::from(format!("chart-{editor}-{}", table.lines.start)),
            cx.app,
            |_, _| View::default(),
        );
        let view = *state.read(cx.app);
        let mut header = h_flex().w_full().flex_none().gap_1().child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(table.header[1].clone()),
        );
        if !view.data
            && self.year > 0
            && self
                .points
                .last()
                .zip(self.points.first())
                .is_some_and(|(end, start)| end.slot - start.slot >= self.year * 2)
        {
            let range = state.clone();
            header = header.child(
                div()
                    .id("chart-range")
                    .cursor_pointer()
                    .rounded_md()
                    .px_2()
                    .hover(|item| item.bg(rgb(0xf4f6f7)))
                    .tooltip(ui::Tooltip::text("Change date range"))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        range.update(cx, |view, _| {
                            view.range = (view.range + 1) % 3;
                            view.focus = None
                        });
                        window.refresh();
                    })
                    .child(["2 years", "3 years", "All time"][view.range]),
            );
        }
        let toggle = state.clone();
        header = header.child(
            div()
                .id("chart-toggle")
                .debug_selector(|| "chart-toggle".into())
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .text_color(rgb(0x0071e3))
                .bg(rgb(0xe8f3fd))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    toggle.update(cx, |view, _| view.data = !view.data);
                    window.refresh();
                })
                .child(if view.data { "Chart" } else { "Data" }),
        );
        let width = f32::from(cx.max_width - cx.margins.gutter.full_width()) - 36.;
        v_flex()
            .size_full()
            .gap_2()
            .p_3()
            .text_size(px(13.))
            .line_height(px(18.))
            .bg(gpui::white())
            .text_color(rgb(0x232e32))
            .border_1()
            .border_color(rgb(0xdce1e4))
            .rounded_md()
            .overflow_hidden()
            .child(header)
            .child(if view.data {
                div()
                    .id("chart-grid")
                    .debug_selector(|| "chart-grid".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(grid)
                    .into_any_element()
            } else {
                self.plot(table, state, view, width)
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn table(source: &str) -> Table {
        brief_format::tables(source).remove(0)
    }

    #[test]
    fn calendar_comparisons_use_matching_dates_and_units() {
        let rates = table(
            "Month | Rate | N\n---|---|---\n2024-12 | 60% | 120\n2025-11 | 63% | 152\n2025-12 | 64% | 144",
        );
        let chart = Chart::parse(&rates).expect("trend");
        assert_eq!(chart.shift(2, 1, &rates), "+1.0 pts vs 2025-11");
        assert_eq!(chart.shift(2, 12, &rates), "+4.0 pts vs 2024-12");
        assert_eq!(chart.shift(1, 1, &rates), "n/a");
        let weekly =
            table("Week | Revenue\n---|---\n2025-01-06 | $0\n2025-01-13 | $80\n2025-01-20 | $100");
        let chart = Chart::parse(&weekly).expect("trend");
        assert_eq!(chart.shift(1, 1, &weekly), "n/a");
        assert_eq!(chart.shift(2, 1, &weekly), "+25.0% vs 2025-01-13");
    }

    #[test]
    fn uncertain_or_inconsistent_tables_stay_tables() {
        for rows in [
            "2025-10 | 10%\n2025-11 | 20",
            "2025-10 | 5\n2025-11 | Unknown",
            "2025-11 | 5\n2025-11 | 7",
            "2025-11 | 5\n2025-10 | 7",
            "bad | 5\nworse | 7",
        ] {
            assert!(Chart::parse(&table(&format!("Month | Rate\n---|---\n{rows}"))).is_none());
        }
        assert!(Chart::parse(&table("Stage | Users\n---|---\nVisit | 105\nPaid | 6")).is_some());
    }
}
