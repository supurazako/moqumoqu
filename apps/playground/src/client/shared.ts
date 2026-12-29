interface LessonLink {
  id: number;
  path: string;
  label: string;
}

export const LESSONS: LessonLink[] = [
  { id: 1, path: "/lesson/1", label: "Publish / Subscribe" },
  { id: 2, path: "/lesson/2", label: "Group / Object" },
  { id: 3, path: "/lesson/3", label: "Late join / cache" },
  { id: 4, path: "/lesson/4", label: "Pause / Resume" },
  { id: 5, path: "/lesson/5", label: "Token auth" },
];

export function renderLessonNav(currentPath: string): void {
  const nav = document.getElementById("lesson-nav");
  if (!nav) return;
  const inner = document.createElement("div");
  inner.className = "lesson-nav-inner";
  const title = document.createElement("p");
  title.className = "lesson-nav-title";
  title.textContent = "Lessons";
  inner.append(title);
  for (const lesson of LESSONS) {
    const link = document.createElement("a");
    link.href = lesson.path;
    link.className = "lesson-link";
    if (lesson.path === currentPath) {
      link.classList.add("current");
      link.setAttribute("aria-current", "page");
    }
    const number = document.createElement("span");
    number.className = "lesson-number";
    number.textContent = `Lesson ${lesson.id}`;
    const label = document.createElement("span");
    label.textContent = lesson.label;
    link.append(number, label);
    inner.append(link);
  }
  nav.replaceChildren(inner);
}
