"""chart.py - draws the pictures of results.py as SVG, with nothing but Python"""
import math
from xml.sax.saxutils import escape

COLORS = "#257de0", "#f47230", "#00b894", "#191919"  # for the first four lines. Color-blind people can tell them apart, too.
GRAY = "#777777"  # for all others
WIDTH, HEIGHT = 480, 290  # of a panel, with the room around it, which is in the next line
LEFT, RIGHT, TOP, BOTTOM = 52, 16, 34, 46
STYLE = (
    "text { font: 12px system-ui, -apple-system, 'Segoe UI', sans-serif; fill: #666 } .name { font-size: 14px; font-weight: 600; "
    "fill: #191919 } .grid { stroke: #e7e7e7 } .line { fill: none; stroke-linejoin: round; stroke-linecap: round } "
    "circle { stroke: #fff; stroke-width: 1.5 }"
)


def step(length):
    """A round number that fits into a length about three to eight times"""
    least = 10 ** math.floor(math.log10(length / 8))
    return next(least * k for k in (1, 2, 5, 10) if length / (least * k) <= 8)


def ticks(low, high):
    """Round numbers for a logarithmic scale, from just below the lowest point to just above the highest"""
    numbers = [10**k * f for k in range(math.floor(math.log10(low)), math.ceil(math.log10(high)) + 1) for f in (1, 2, 5)]
    first, last = max(x for x in numbers if x <= low), min(x for x in numbers if x >= high)
    return {x: f"{x:,g}" for x in numbers if first <= x <= last}


def text(x, y, words, anchor="middle", more=""):
    return f'<text x="{x:.1f}" y="{y:.1f}" text-anchor="{anchor}"{more}>{escape(words)}</text>'


def free_place(words, x, y, taken, right, bottom):
    """Something written beside a point, where it covers nothing. None if there is no such place."""
    width = 6.2 * len(words)
    for dx, dy, anchor in ((8, 4, "start"), (0, -9, "middle"), (0, 18, "middle"), (-8, 4, "end"), (7, -7, "start"), (-7, 15, "end")):
        a = x + dx - {"start": 0, "middle": width / 2, "end": width}[anchor]
        box = a, y + dy - 10, a + width, y + dy + 2
        inside = box[0] > LEFT and box[1] > TOP and box[2] < right and box[3] < bottom
        if inside and not any(box[0] < t[2] and t[0] < box[2] and box[1] < t[3] and t[1] < box[3] for t in taken):
            taken.append(box)
            return text(x + dx, y + dy, words, anchor)


def panel(name, lines, x_range, y_range, x_ticks, y_ticks, labels):
    """One of the small charts, with a line for each of {who: [(x, y)]}. The scale for x is logarithmic."""
    right, bottom = WIDTH - RIGHT, HEIGHT - BOTTOM
    place = lambda x, y: (
        LEFT + math.log(x / x_range[0]) / math.log(x_range[1] / x_range[0]) * (right - LEFT),
        bottom - (y - y_range[0]) / (y_range[1] - y_range[0]) * (bottom - TOP),
    )
    out = [text(LEFT, TOP - 14, name, "start", ' class="name"')]
    digits = max(0, -math.floor(math.log10(y_ticks[1] - y_ticks[0])))
    for y in y_ticks:
        at = place(x_range[0], y)[1]
        out += [f'<path class="grid" d="M{LEFT} {at:.1f}H{right}"/>', text(LEFT - 8, at + 4, f"{y:.{digits}f}", "end")]
    out += [text(place(x, y_range[0])[0], bottom + 18, words) for x, words in x_ticks.items()]
    points = {who: [place(*p) for p in line] for who, line in lines.items()}
    taken = [(x - 5, y - 5, x + 5, y + 5) for line in points.values() for x, y in line]
    for (ax, ay), (bx, by) in (ends for line in points.values() for ends in zip(line, line[1:])):
        between = [(ax + (bx - ax) * k / 30, ay + (by - ay) * k / 30) for k in range(1, 30)]
        taken += [(x - 1, y - 1, x + 1, y + 1) for x, y in between]
    for i, (who, line) in reversed([*enumerate(points.items())]):  # the most important ones on top
        color, width, radius = (COLORS[i], 2.5 if i == 0 else 2, 4) if i < len(COLORS) else (GRAY, 1.5, 3)
        out.append(f'<polyline class="line" stroke="{color}" stroke-width="{width}" points="{" ".join(f"{x:.1f},{y:.1f}" for x, y in line)}"/>')
        out += [f'<circle cx="{x:.1f}" cy="{y:.1f}" r="{radius}" fill="{color}"/>' for x, y in line]
    for who, line in points.items():
        out += [free_place(words, *line[k], taken, right, bottom) or "" for k, words in labels.get(who, {}).items()] if line else []
    return "".join(out)


def draw(title, x_name, y_name, panels, legend, x_ticks=None, start=None, labels={}):
    """A picture with a small chart for each of {name: {who: [(x, y)]}}. legend: names for the lines that have a color, and one
    for all others. x_ticks: {x: what is written there}. start: where y begins, if it isn't at the lowest point. labels: {name
    of a chart: {who: {number of a point: words}}}"""
    all_points = [p for lines in panels.values() for line in lines.values() for p in line]
    x_ticks = x_ticks or ticks(min(x for x, _ in all_points), max(x for x, _ in all_points))
    ys = [y for _, y in all_points] + [start] * (start is not None)
    d = step(max(ys) - min(ys) or 1)
    first, last = math.floor(min(ys) / d), math.ceil(max(ys) / d)
    y_ticks = [d * k for k in range(first, max(last, first + 1) + 1)]
    x_range = min([x for x, _ in all_points] + [*x_ticks]) / 1.1, max([x for x, _ in all_points] + [*x_ticks]) * 1.1
    columns = min(2, len(panels))
    width, height = columns * WIDTH, 40 + math.ceil(len(panels) / columns) * HEIGHT
    out = f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}" role="img">'
    out += f'<title>{escape(title)}</title><style>{STYLE}</style><rect width="{width}" height="{height}" fill="#fff"/>'
    x = LEFT
    for i, words in enumerate(legend):
        color = COLORS[i] if i < len(COLORS) else GRAY
        out += f'<path d="M{x} 22h22" stroke="{color}" stroke-width="2.5"/><circle cx="{x + 11}" cy="22" r="4" fill="{color}"/>'
        out += text(x + 30, 26, words, "start")
        x += 54 + 6.4 * len(words)
    for i, (name, lines) in enumerate(panels.items()):
        inside = panel(name, lines, x_range, (y_ticks[0], y_ticks[-1]), x_ticks, y_ticks, labels.get(name, {}))
        inside += text((LEFT + WIDTH - RIGHT) / 2, HEIGHT - 10, x_name)
        inside += text(0, 0, y_name, more=f' transform="translate(13 {(TOP + HEIGHT - BOTTOM) / 2}) rotate(-90)"')
        out += f'<g transform="translate({i % columns * WIDTH} {40 + i // columns * HEIGHT})">{inside}</g>'
    return out + "</svg>\n"
