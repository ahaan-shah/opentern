document.documentElement.classList.add("js");

// Light/dark: follows the system until you pick one with the switch.
const root = document.documentElement;
const systemDark = matchMedia("(prefers-color-scheme: dark)");
const themeMeta = document.querySelector('meta[name="theme-color"]');
function isDark() {
  return root.dataset.theme ? root.dataset.theme === "dark" : systemDark.matches;
}
function syncTheme() {
  const dark = isDark();
  root.toggleAttribute("data-dark", dark);
  themeMeta.content = dark ? "#14181F" : "#F5F8F6";
  // The launch video's poster is the home shot in the page's theme.
  const video = document.querySelector(".hero-shot video");
  if (video) video.poster = dark ? video.dataset.dark : video.dataset.light;
}
// What the switch is heading to, so quick clicks during the crossfade stay in step.
let wantDark = isDark();
systemDark.addEventListener("change", () => {
  syncTheme();
  wantDark = isDark();
});
syncTheme();
document.querySelector(".mode").addEventListener("click", () => {
  wantDark = !wantDark;
  const next = wantDark ? "dark" : "light";
  const flip = () => {
    // Back to following the system when the pick matches it.
    if ((next === "dark") === systemDark.matches) delete root.dataset.theme;
    else root.dataset.theme = next;
    try {
      if (root.dataset.theme) localStorage.setItem("theme", root.dataset.theme);
      else localStorage.removeItem("theme");
    } catch {}
    syncTheme();
  };
  if (document.startViewTransition && !matchMedia("(prefers-reduced-motion: reduce)").matches) document.startViewTransition(flip);
  else flip();
});

// Launch video: a play button over the poster; the browser's controls once it starts.
{
  const shot = document.querySelector(".hero-shot");
  const video = shot.querySelector("video");
  video.controls = false;
  shot.querySelector(".play").addEventListener("click", () => {
    video.controls = true;
    video.play();
  });
  video.addEventListener("play", () => shot.classList.add("playing"));
}

// Tour: a sidebar of pages, crossfading between screenshots.
const captions = [
  "Charts laid out the way TradingView has them, with its built-in indicators and logos for every coin and company. Each workspace up top keeps its own.",
  "Your own arrangement of panels: a chart, its backtest, a watchlist and the order book, or whatever you work with. Drag any of them somewhere else.",
  "Text along your lines, zones, alert lines you drag, and your favourite tools on a bar of their own.",
  "A whole market as a heatmap: the S&P 500, the NIFTY 500 or the top 150 coins, by sector, over a day, a week, a month, six months or a year. Here on a desk with a watchlist and the calendar.",
  "Write Pine Script, Python, Luau, JavaScript or TypeScript. Save, and the chart and its backtest beside it reload.",
  "TradingView’s Strategy Report, with the same tabs, metrics and trade list.",
  "Optimize a strategy’s inputs and see the best ones on a heatmap, walk it forward, or stress it with Monte Carlo, with the chart and its report on the same desk.",
  "Claude Code, Codex, Antigravity or OpenCode, beside the chart: anything you can do in Opentern, it can do too.",
  "Up to eight charts at once, with symbol, interval, crosshair and time kept in sync.",
  "Screen your watchlists and indices on price, change, volume, or any indicator or script. An index gets a card of its own, above its members. Keep a chart beside it.",
  "Build your own index, weighted by free float like NSE’s, give it an icon, and see its valuation, growth, margins and returns from a month to a year, member by member.",
  "Every month of every year at a glance, with a slider to pick the years.",
  "Twelve themes and nine fonts, data providers, symbol logos and updates, all in one calm page.",
];
// Each tabbed section (the tour, the agents): its own tabs, frames and caption.
function tabbed(section, captions) {
  const tabs = [...section.querySelectorAll(".tabs button")];
  const frames = [...section.querySelectorAll(".frames img")];
  const caption = section.querySelector(".caption");
  function show(i) {
    tabs.forEach((t, j) => t.setAttribute("aria-selected", String(i === j)));
    frames.forEach((f, j) => f.classList.toggle("on", i === j));
    caption.textContent = captions[i];
  }
  tabs.forEach((t, i) => t.addEventListener("click", () => show(i)));
  section.querySelector(".tabs").addEventListener("keydown", (e) => {
    const i = tabs.findIndex((t) => t.getAttribute("aria-selected") === "true");
    const d = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
    if (!d) return;
    e.preventDefault();
    const n = (i + d + tabs.length) % tabs.length;
    show(n);
    tabs[n].focus();
  });
  show(0);
}
tabbed(document.querySelector("#tour"), captions);
tabbed(document.querySelector("#agent"), [
  "Claude Code wrote a Supertrend strategy, checked it, put it on the chart and read back the Strategy Report.",
  "Codex found the last pullback, measured it with a Fib and drew a long sized to risk 1% of a 10k account.",
  "Antigravity marked the support zones price keeps bouncing from and the swing high overhead.",
  "OpenCode, on a model running on this computer, made a desk for day trading and set alerts at yesterday’s high and low.",
]);

// Install: pick the visitor's platform, copy on click.
const seg = document.querySelector(".seg");
const panes = document.querySelector(".panes");
const pill = document.createElement("span");
pill.className = "pill";
seg.prepend(pill);
seg.classList.add("ready");
const calm = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
// The pill under the selected tab (`slide`: moving there, else jumping).
function place(slide) {
  const b = seg.querySelector('[aria-selected="true"]');
  pill.style.transition = slide ? "" : "none";
  pill.style.width = `${b.offsetWidth}px`;
  pill.style.transform = `translateX(${b.offsetLeft}px)`;
}
function pick(os, animate = false) {
  const was = panes.offsetHeight;
  document.querySelectorAll(".seg button").forEach((b) => b.setAttribute("aria-selected", String(b.dataset.os === os)));
  const shown = [];
  document.querySelectorAll(".installer [data-os]:not(button)").forEach((el) => {
    el.hidden = el.dataset.os !== os;
    if (!el.hidden) shown.push(el);
  });
  place(animate);
  if (!animate || calm()) return;
  for (const el of shown) {
    el.classList.remove("entering");
    void el.offsetWidth;
    el.classList.add("entering");
  }
  // From the old height to the new one, then back to fitting its content.
  const now = panes.offsetHeight;
  if (now === was) return;
  panes.classList.add("moving");
  panes.style.height = `${was}px`;
  void panes.offsetHeight;
  panes.style.height = `${now}px`;
  const done = (e) => {
    if (e && e.target !== panes) return;
    panes.style.height = "";
    panes.classList.remove("moving");
    panes.removeEventListener("transitionend", done);
  };
  panes.addEventListener("transitionend", done);
}
document.querySelectorAll(".seg button").forEach((b) => b.addEventListener("click", () => pick(b.dataset.os, true)));
addEventListener("resize", () => place(false));
document.fonts?.ready.then(() => place(false));
const platform = navigator.userAgentData?.platform || navigator.platform || navigator.userAgent;
if (/Win/i.test(platform)) pick("win");
else if (/Mac/i.test(platform)) pick("mac");
else pick("linux");

document.querySelectorAll(".copy").forEach((btn) => {
  btn.addEventListener("click", async () => {
    const text = btn.parentElement.querySelector("code").textContent;
    try {
      await navigator.clipboard.writeText(text);
      btn.textContent = "Copied";
    } catch {
      const r = document.createRange();
      r.selectNodeContents(btn.parentElement.querySelector("code"));
      getSelection().removeAllRanges();
      getSelection().addRange(r);
      btn.textContent = "Selected";
    }
    clearTimeout(btn._t);
    btn._t = setTimeout(() => (btn.textContent = "Copy"), 1600);
  });
});

// Decks: the current card in front, its neighbours half showing behind it.
const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
document.querySelectorAll(".deck").forEach((deck) => {
  const cards = [...deck.querySelectorAll(".card")];
  const n = cards.length;
  const label = deck.nextElementSibling?.classList.contains("deck-label") ? deck.nextElementSibling : null;
  const auto = Number(deck.dataset.auto) || 0;
  let at = 0;
  let timer;
  function lay() {
    cards.forEach((c, i) => {
      // Offset from the front card, wrapped so the deck is a loop.
      const d = ((i - at + n + Math.floor(n / 2)) % n) - Math.floor(n / 2);
      const a = Math.abs(d);
      const scale = a === 0 ? 1 : a === 1 ? 0.86 : 0.74;
      c.style.transform = `translateX(${d * (a > 1 ? 70 : 50)}%) scale(${scale})`;
      c.style.zIndex = String(30 - a * 10);
      c.style.opacity = a === 0 ? "1" : a === 1 ? "0.5" : "0";
      c.style.filter = a === 0 ? "none" : "blur(1.5px)";
      c.classList.toggle("back", a !== 0);
      c.setAttribute("aria-hidden", String(a !== 0));
    });
    if (label) {
      const c = cards[at];
      label.querySelector("span").textContent = c.dataset.name;
    }
  }
  function go(step) {
    at = (at + step + n) % n;
    lay();
    restart();
  }
  function restart() {
    clearTimeout(timer);
    if (auto && !still) timer = setTimeout(() => !document.hidden && go(1), auto);
  }
  deck.querySelector(".prev").addEventListener("click", () => go(-1));
  deck.querySelector(".next").addEventListener("click", () => go(1));
  if (auto) {
    deck.addEventListener("mouseenter", () => clearTimeout(timer));
    deck.addEventListener("mouseleave", restart);
    document.addEventListener("visibilitychange", restart);
  }
  lay();
  restart();
});

// In-page links glide to their section instead of jumping, and stop if you scroll yourself.
let glide = 0;
function glideTo(target) {
  const barH = document.querySelector(".top").offsetHeight;
  const from = scrollY;
  // Land a section's heading just under the top bar, so the whole section is in view.
  const anchor = target.querySelector(":scope > h2") || target;
  const gap = anchor === target ? 8 : 20;
  const to = Math.max(0, Math.min(anchor.getBoundingClientRect().top + from - barH - gap, document.documentElement.scrollHeight - innerHeight));
  const dist = to - from;
  if (still || Math.abs(dist) < 2) return scrollTo({ top: to, behavior: "instant" });
  const ms = Math.min(1300, 550 + Math.abs(dist) * 0.25);
  const ease = (t) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);
  const id = ++glide;
  const t0 = performance.now();
  const step = (now) => {
    if (id !== glide) return;
    const t = Math.min(1, (now - t0) / ms);
    scrollTo({ top: from + dist * ease(t), behavior: "instant" });
    if (t < 1) requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
}
["wheel", "touchstart", "keydown"].forEach((ev) => addEventListener(ev, () => glide++, { passive: true }));
document.addEventListener("click", (e) => {
  const a = e.target.closest('a[href^="#"]');
  if (!a || e.metaKey || e.ctrlKey || e.shiftKey || e.button !== 0) return;
  const id = a.getAttribute("href").slice(1);
  const target = id ? document.getElementById(id) : document.body;
  if (!target) return;
  e.preventDefault();
  history.pushState(null, "", id ? `#${id}` : location.pathname);
  glideTo(target);
});

// Soft entrance on scroll; a quiet border on the top bar once you've moved.
const io = new IntersectionObserver(
  (entries) => entries.forEach((e) => e.isIntersecting && (e.target.classList.add("in"), io.unobserve(e.target))),
  { rootMargin: "0px 0px -8% 0px" },
);
document.querySelectorAll(".reveal").forEach((el) => io.observe(el));
const bar = document.querySelector(".top");
addEventListener("scroll", () => bar.classList.toggle("scrolled", scrollY > 8), { passive: true });
