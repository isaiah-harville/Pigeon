"""Drawing primitives for the How It Works diagrams: boxes, arrows, text, and sequence lanes."""

import hashlib
import json
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / "docs" / "diagrams"

INK = "#1e1e1e"
MUTED = "#495057"
FILL = {
    "device": "#a5d8ff",
    "relay": "#e9ecef",
    "apple": "#e9ecef",
    "private": "#ffc9c9",
    "public": "#b2f2bb",
    "note": "#fff3bf",
    "step": "#d0bfff",
    "plain": "#ffffff",
}
FONT = 5
CHAR = 0.5
LINE = 1.25


def seed(*parts: object) -> int:
    digest = hashlib.sha256("/".join(map(str, parts)).encode()).digest()
    return int.from_bytes(digest[:4], "big") >> 1


def wrap(text: str, width: float, size: int) -> str:
    limit = max(8, int(width / (size * CHAR)))
    lines: list[str] = []
    for paragraph in text.split("\n"):
        line = ""
        for word in paragraph.split():
            if line and len(line) + 1 + len(word) > limit:
                lines.append(line)
                line = word
            else:
                line = f"{line} {word}" if line else word
        lines.append(line)
    return "\n".join(lines)


def text_size(text: str, size: int) -> tuple[float, float]:
    lines = text.split("\n")
    return max(len(line) for line in lines) * size * CHAR, len(lines) * size * LINE


class Scene:
    def __init__(self, name: str) -> None:
        self.name = name
        self.elements: list[dict] = []
        self.count = 0

    def _id(self, kind: str) -> str:
        self.count += 1
        return f"{self.name}-{kind}-{self.count}"

    def _base(self, kind: str, x: float, y: float, w: float, h: float) -> dict:
        element_id = self._id(kind)
        return {
            "id": element_id,
            "type": kind,
            "x": round(x, 1),
            "y": round(y, 1),
            "width": round(w, 1),
            "height": round(h, 1),
            "angle": 0,
            "strokeColor": INK,
            "backgroundColor": "transparent",
            "fillStyle": "solid",
            "strokeWidth": 2,
            "strokeStyle": "solid",
            "roughness": 1,
            "opacity": 100,
            "groupIds": [],
            "frameId": None,
            "roundness": None,
            "seed": seed(self.name, element_id),
            "version": 1,
            "versionNonce": seed(self.name, element_id, "nonce"),
            "isDeleted": False,
            "boundElements": [],
            "updated": 1,
            "link": None,
            "locked": False,
        }

    def text(
        self,
        x: float,
        y: float,
        text: str,
        size: int = 20,
        color: str = INK,
        align: str = "left",
        width: float | None = None,
        container: str | None = None,
    ) -> dict:
        if width:
            text = wrap(text, width, size)
        w, h = text_size(text, size)
        if align == "center":
            x -= w / 2
        element = self._base("text", x, y, w, h)
        element.update(
            strokeColor=color,
            text=text,
            originalText=text,
            fontSize=size,
            fontFamily=FONT,
            textAlign=align,
            verticalAlign="middle" if container else "top",
            containerId=container,
            lineHeight=LINE,
            autoResize=True,
        )
        self.elements.append(element)
        return element

    def box(
        self,
        x: float,
        y: float,
        w: float,
        label: str,
        fill: str = "plain",
        size: int = 20,
        h: float | None = None,
        shape: str = "rectangle",
        dashed: bool = False,
    ) -> dict:
        wrapped = wrap(label, w - 28, size)
        _, text_h = text_size(wrapped, size)
        h = h or text_h + 30
        element = self._base(shape, x, y, w, h)
        element.update(
            backgroundColor=FILL[fill],
            roundness={"type": 3} if shape == "rectangle" else None,
            strokeStyle="dashed" if dashed else "solid",
        )
        self.elements.append(element)
        label_el = self.text(
            x + w / 2,
            y + (h - text_h) / 2,
            wrapped,
            size,
            align="center",
            container=element["id"],
        )
        element["boundElements"].append({"id": label_el["id"], "type": "text"})
        return element

    def line(
        self, x1: float, y1: float, x2: float, y2: float, dashed: bool = False
    ) -> dict:
        element = self._base("line", x1, y1, x2 - x1, y2 - y1)
        element.update(
            strokeColor=MUTED,
            strokeWidth=1,
            strokeStyle="dashed" if dashed else "solid",
            points=[[0, 0], [x2 - x1, y2 - y1]],
            lastCommittedPoint=None,
            startBinding=None,
            endBinding=None,
            startArrowhead=None,
            endArrowhead=None,
        )
        self.elements.append(element)
        return element

    def arrow(
        self,
        points: list[tuple[float, float]],
        start: dict | None = None,
        end: dict | None = None,
        dashed: bool = False,
        both: bool = False,
    ) -> dict:
        x0, y0 = points[0]
        rel = [[round(px - x0, 1), round(py - y0, 1)] for px, py in points]
        xs = [p[0] for p in rel]
        ys = [p[1] for p in rel]
        element = self._base("arrow", x0, y0, max(xs) - min(xs), max(ys) - min(ys))
        element.update(
            roundness={"type": 2},
            strokeStyle="dashed" if dashed else "solid",
            points=rel,
            lastCommittedPoint=None,
            startBinding={"elementId": start["id"], "focus": 0, "gap": 6}
            if start
            else None,
            endBinding={"elementId": end["id"], "focus": 0, "gap": 6} if end else None,
            startArrowhead="arrow" if both else None,
            endArrowhead="arrow",
            elbowed=False,
        )
        for target in (start, end):
            if target:
                target["boundElements"].append({"id": element["id"], "type": "arrow"})
        self.elements.append(element)
        return element

    def connect(
        self,
        a: dict,
        b: dict,
        label: str = "",
        dashed: bool = False,
        both: bool = False,
        axis: str = "",
    ) -> None:
        ax, ay = a["x"] + a["width"] / 2, a["y"] + a["height"] / 2
        bx, by = b["x"] + b["width"] / 2, b["y"] + b["height"] / 2
        horizontal = axis == "h" or (axis != "v" and abs(bx - ax) >= abs(by - ay))
        if horizontal:
            sx = a["x"] + a["width"] if bx > ax else a["x"]
            ex = b["x"] if bx > ax else b["x"] + b["width"]
            points = [(sx, ay), (ex, by)]
            mid = ((sx + ex) / 2, min(ay, by))
        else:
            sy = a["y"] + a["height"] if by > ay else a["y"]
            ey = b["y"] if by > ay else b["y"] + b["height"]
            points = [(ax, sy), (bx, ey)]
            mid = (max(ax, bx) + 12, (sy + ey) / 2 - 12)
        self.arrow(points, a, b, dashed, both)
        if label:
            if horizontal:
                self.text(mid[0], mid[1] - 34, label, 16, MUTED, "center")
            else:
                self.text(mid[0], mid[1], label, 16, MUTED)

    def title(self, text: str, subtitle: str = "") -> None:
        self.text(0, -110, text, 32)
        if subtitle:
            self.text(0, -62, subtitle, 18, MUTED)

    def legend(self, x: float, y: float) -> None:
        self.box(x, y, 210, "Private: never leaves the device", "private", 16)
        self.box(x + 230, y, 170, "Public: safe to share", "public", 16)
        self.box(x + 420, y, 200, "Sees only ciphertext", "relay", 16)

    def save(self) -> Path:
        scene = {
            "type": "excalidraw",
            "version": 2,
            "source": "https://github.com/isaiah-harville/Pigeon/blob/main/scripts/diagrams/build.py",
            "elements": self.elements,
            "appState": {"viewBackgroundColor": "#ffffff", "gridSize": None},
            "files": {},
        }
        path = OUT / f"{self.name}.excalidraw"
        path.write_text(json.dumps(scene, indent=2) + "\n")
        return path


class Sequence:
    """Actors across the top, lifelines down, messages as horizontal arrows."""

    GAP = 400
    WIDTH = 260
    NOTE = 340

    def __init__(self, scene: Scene, actors: list[tuple[str, str, str]]) -> None:
        self.scene = scene
        self.x: dict[str, float] = {}
        self.y = 120.0
        for i, (key, label, fill) in enumerate(actors):
            left = i * self.GAP
            scene.box(left, 0, self.WIDTH, label, fill, 20, h=80)
            self.x[key] = left + self.WIDTH / 2
        self.keys = [a[0] for a in actors]

    def msg(self, a: str, b: str, label: str, dashed: bool = False) -> None:
        xa, xb = self.x[a], self.x[b]
        span = abs(xb - xa) - 30
        wrapped = wrap(label, span, 16)
        _, h = text_size(wrapped, 16)
        self.scene.text((xa + xb) / 2, self.y, wrapped, 16, INK, "center")
        self.y += h + 8
        direction = 1 if xb > xa else -1
        self.scene.arrow(
            [(xa + 6 * direction, self.y), (xb - 6 * direction, self.y)], dashed=dashed
        )
        self.y += 34

    def note(self, keys: list[str], label: str, fill: str = "note") -> None:
        xs = [self.x[k] for k in keys]
        half = (self.NOTE if len(keys) == 1 else self.WIDTH) / 2
        left = min(xs) - half + 10
        right = max(xs) + half - 10
        element = self.scene.box(left, self.y, right - left, label, fill, 16)
        self.y += element["height"] + 26

    def finish(self) -> None:
        bottom = self.y + 10
        for key in self.keys:
            self.scene.line(self.x[key], 80, self.x[key], bottom, dashed=True)
        self.scene.elements.sort(key=lambda e: 0 if e["type"] == "line" else 1)
