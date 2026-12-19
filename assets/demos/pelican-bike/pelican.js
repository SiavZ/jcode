// Purpose: Animate the coastal scene and coordinate the rider, foreground and playback clock.
// Invariants: Use a twelve-second loop. Manual seeks wrap in both directions and resizing preserves the cover transform.
// Outbound module/file tree:
// assets/demos/pelican-bike/pelican.js
// ├── assets/demos/pelican-bike/rider.js
// └── external: DOM and Canvas 2D [runtime]
// Inbound consuming file tree:
// assets/demos/pelican-bike/pelican.js
// └── assets/demos/pelican-bike/index.html
(() => {
  'use strict';

  const canvas = document.querySelector('#pelican-canvas');
  const ctx = canvas.getContext('2d');
  const W = 1600;
  const H = 900;
  const LOOP = 12;
  const TAU = Math.PI * 2;

  const C = {
    ink: '#173642',
    deepInk: '#102b35',
    cream: '#fff7df',
    paper: '#f8edcf',
    coral: '#e8644a',
    coralDark: '#c84e3d',
    peach: '#ee9a72',
    apricot: '#f2b07e',
    sun: '#f7d386',
    sea: '#337f88',
    seaDeep: '#245e68',
    seaLight: '#7bb9ae',
    mint: '#a7c6ae',
    grass: '#2e6663',
    gold: '#e6aa52'
  };

  let cssWidth = innerWidth;
  let cssHeight = innerHeight;
  let dpr = 1;
  let startedAt = performance.now();
  const requestedTime = Number(new URLSearchParams(location.search).get('t'));
  let manualTime = Number.isFinite(requestedTime) && location.search.includes('t=')
    ? ((requestedTime % LOOP) + LOOP) % LOOP
    : null;

  const mod = (n, m) => ((n % m) + m) % m;

  function resize() {
    cssWidth = innerWidth;
    cssHeight = innerHeight;
    dpr = Math.min(devicePixelRatio || 1, 2);
    canvas.width = Math.round(cssWidth * dpr);
    canvas.height = Math.round(cssHeight * dpr);
    canvas.style.width = `${cssWidth}px`;
    canvas.style.height = `${cssHeight}px`;
  }

  function path(fill, stroke = null, width = 1) {
    if (fill) {
      ctx.fillStyle = fill;
      ctx.fill();
    }
    if (stroke) {
      ctx.strokeStyle = stroke;
      ctx.lineWidth = width;
      ctx.stroke();
    }
  }

  function line(points, color, width, close = false) {
    ctx.beginPath();
    points.forEach(([x, y], i) => i ? ctx.lineTo(x, y) : ctx.moveTo(x, y));
    if (close) ctx.closePath();
    ctx.strokeStyle = color;
    ctx.lineWidth = width;
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.stroke();
  }

  function ellipse(x, y, rx, ry, fill, rotation = 0, stroke = null, width = 1) {
    ctx.beginPath();
    ctx.ellipse(x, y, rx, ry, rotation, 0, TAU);
    path(fill, stroke, width);
  }

  function circle(x, y, r, fill, stroke = null, width = 1) {
    ellipse(x, y, r, r, fill, 0, stroke, width);
  }

  function drawSky(p, cycle) {
    const gradient = ctx.createLinearGradient(0, 0, 0, 620);
    gradient.addColorStop(0, '#e77a5f');
    gradient.addColorStop(.46, '#ef9c75');
    gradient.addColorStop(1, '#f4c696');
    ctx.fillStyle = gradient;
    ctx.fillRect(0, 0, W, H);

    const halo = ctx.createRadialGradient(1268, 178, 20, 1268, 178, 226);
    halo.addColorStop(0, 'rgba(255,244,190,.9)');
    halo.addColorStop(.34, 'rgba(248,214,139,.45)');
    halo.addColorStop(1, 'rgba(248,214,139,0)');
    ctx.fillStyle = halo;
    ctx.fillRect(1020, -60, 500, 500);
    circle(1268, 178, 84, C.sun);
    circle(1268, 178, 67, '#f9dda0');

    ctx.globalAlpha = .12;
    for (let i = 0; i < 7; i++) {
      const y = 96 + i * 49;
      const drift = Math.sin(cycle + i * .8) * (8 + i * 2);
      ctx.beginPath();
      ctx.moveTo(560 + drift, y);
      ctx.bezierCurveTo(765, y - 30, 960, y + 20, 1160, y - 8);
      ctx.strokeStyle = C.cream;
      ctx.lineWidth = 2;
      ctx.stroke();
    }
    ctx.globalAlpha = 1;

    drawCloud(705 + Math.sin(cycle) * 24, 158, .82, .38);
    drawCloud(1425 + Math.sin(cycle + 2) * 18, 304, .54, .26);
    drawCloud(410 + Math.sin(cycle + 4) * 14, 358, .42, .18);

    ctx.globalAlpha = .7;
    drawBird(795 + Math.sin(cycle) * 10, 277, 1.1, cycle * 3);
    drawBird(845 + Math.sin(cycle + 1) * 8, 307, .7, cycle * 3 + 1);
    drawBird(1470 + Math.sin(cycle + 2) * 8, 232, .55, cycle * 3 + 2);
    ctx.globalAlpha = 1;
  }

  function drawCloud(x, y, scale, alpha) {
    ctx.save();
    ctx.translate(x, y);
    ctx.scale(scale, scale);
    ctx.globalAlpha = alpha;
    ctx.fillStyle = C.cream;
    ctx.beginPath();
    ctx.moveTo(-112, 24);
    ctx.bezierCurveTo(-104, -7, -72, -16, -50, -5);
    ctx.bezierCurveTo(-39, -54, 31, -65, 52, -15);
    ctx.bezierCurveTo(83, -29, 116, -2, 110, 26);
    ctx.bezierCurveTo(58, 38, -48, 39, -112, 24);
    ctx.fill();
    ctx.restore();
  }

  function drawBird(x, y, scale, flap) {
    const wing = Math.sin(flap) * 6;
    ctx.save();
    ctx.translate(x, y);
    ctx.scale(scale, scale);
    ctx.beginPath();
    ctx.moveTo(-22, 2);
    ctx.quadraticCurveTo(-10, -11 - wing, 0, 0);
    ctx.quadraticCurveTo(11, -11 + wing, 24, 2);
    ctx.strokeStyle = C.ink;
    ctx.lineWidth = 3.2;
    ctx.lineCap = 'round';
    ctx.stroke();
    ctx.restore();
  }

  function drawSea(p, cycle) {
    const sea = ctx.createLinearGradient(0, 420, 0, 650);
    sea.addColorStop(0, C.seaLight);
    sea.addColorStop(.48, C.sea);
    sea.addColorStop(1, C.seaDeep);
    ctx.fillStyle = sea;
    ctx.beginPath();
    ctx.moveTo(0, 436);
    ctx.bezierCurveTo(320, 418, 595, 452, 900, 431);
    ctx.bezierCurveTo(1170, 414, 1375, 440, 1600, 424);
    ctx.lineTo(1600, 680);
    ctx.lineTo(0, 680);
    ctx.closePath();
    ctx.fill();

    ctx.save();
    ctx.beginPath();
    ctx.rect(0, 420, W, 250);
    ctx.clip();

    const shimmer = ctx.createLinearGradient(1130, 430, 1390, 640);
    shimmer.addColorStop(0, 'rgba(255,236,174,.42)');
    shimmer.addColorStop(1, 'rgba(255,236,174,0)');
    ctx.fillStyle = shimmer;
    ctx.beginPath();
    ctx.moveTo(1215, 430);
    ctx.lineTo(1330, 430);
    ctx.lineTo(1445, 670);
    ctx.lineTo(1030, 670);
    ctx.closePath();
    ctx.fill();

    for (let row = 0; row < 8; row++) {
      const y = 459 + row * 26;
      const amp = 3 + row * .35;
      const phase = cycle * (1 + row);
      ctx.beginPath();
      for (let x = -180; x <= W + 180; x += 10) {
        const yy = y + Math.sin(x * .035 + phase + row) * amp;
        if (x === -180) ctx.moveTo(x, yy);
        else ctx.lineTo(x, yy);
      }
      ctx.strokeStyle = row % 2 ? 'rgba(255,247,223,.2)' : 'rgba(255,247,223,.38)';
      ctx.lineWidth = row % 3 === 0 ? 3 : 1.6;
      ctx.stroke();
    }
    ctx.restore();

    ctx.fillStyle = '#3a6e69';
    ctx.beginPath();
    ctx.moveTo(0, 503);
    ctx.bezierCurveTo(145, 462, 266, 484, 375, 500);
    ctx.bezierCurveTo(505, 520, 575, 493, 706, 487);
    ctx.lineTo(706, 535);
    ctx.lineTo(0, 550);
    ctx.closePath();
    ctx.fill();

    ctx.fillStyle = '#285954';
    ctx.beginPath();
    ctx.moveTo(1374, 476);
    ctx.bezierCurveTo(1460, 442, 1530, 450, 1600, 430);
    ctx.lineTo(1600, 550);
    ctx.lineTo(1408, 536);
    ctx.closePath();
    ctx.fill();
  }

  function drawRoad(p, cycle) {
    ctx.fillStyle = '#e6b178';
    ctx.beginPath();
    ctx.moveTo(0, 609);
    ctx.bezierCurveTo(350, 570, 610, 620, 900, 596);
    ctx.bezierCurveTo(1190, 573, 1415, 586, 1600, 565);
    ctx.lineTo(1600, H);
    ctx.lineTo(0, H);
    ctx.closePath();
    ctx.fill();

    ctx.beginPath();
    ctx.moveTo(0, 624);
    ctx.bezierCurveTo(350, 585, 610, 635, 900, 611);
    ctx.bezierCurveTo(1190, 588, 1415, 601, 1600, 580);
    ctx.strokeStyle = 'rgba(255,247,223,.72)';
    ctx.lineWidth = 7;
    ctx.stroke();

    const travel = p * 3600;
    ctx.fillStyle = 'rgba(255,247,223,.62)';
    for (let x = -400; x < W + 400; x += 300) {
      const px = mod(x - travel, 2100) - 260;
      ctx.save();
      ctx.translate(px, 790);
      ctx.transform(1, 0, -.18, 1, 0, 0);
      ctx.fillRect(0, 0, 118, 10);
      ctx.restore();
    }

    ctx.globalAlpha = .1;
    for (let i = 0; i < 14; i++) {
      const x = mod(i * 173 - travel * .5, 1800) - 150;
      ellipse(x, 700 + (i % 4) * 47, 48 + (i % 3) * 13, 4, C.ink, -.08);
    }
    ctx.globalAlpha = 1;

    drawRoadsidePlants(travel, cycle);
  }

  function drawRoadsidePlants(travel, cycle) {
    ctx.save();
    for (let i = 0; i < 28; i++) {
      const x = mod(i * 119 - travel * .5, 1800) - 100;
      const y = 608 + (i % 4) * 8;
      const scale = .48 + (i % 5) * .08;
      const sway = Math.sin(cycle * 3 + i) * 5;
      ctx.save();
      ctx.translate(x, y);
      ctx.scale(scale, scale);
      ctx.rotate(sway * Math.PI / 360);
      ctx.strokeStyle = i % 3 ? C.grass : C.ink;
      ctx.lineWidth = 5;
      ctx.lineCap = 'round';
      ctx.beginPath();
      ctx.moveTo(0, 8);
      ctx.quadraticCurveTo(3 + sway, -24, -2, -68);
      ctx.moveTo(0, -15);
      ctx.quadraticCurveTo(-22, -29, -31, -48);
      ctx.moveTo(0, -32);
      ctx.quadraticCurveTo(20, -42, 28, -62);
      ctx.stroke();
      if (i % 5 === 0) {
        circle(-3, -72, 9, i % 10 ? C.cream : C.coral);
        circle(-10, -68, 6, C.sun);
        circle(5, -66, 6, C.sun);
        circle(-3, -62, 6, C.sun);
        circle(-3, -68, 3, C.coralDark);
      }
      ctx.restore();
    }
    ctx.restore();
  }

  function drawForeground(travel, cycle) {
    ctx.save();
    for (let i = 0; i < 13; i++) {
      const x = mod(i * 223 - travel, 1800) - 130;
      const baseY = 920;
      const height = 52 + (i % 5) * 18;
      const sway = Math.sin(cycle * 2 + i * .7) * 6;
      ctx.strokeStyle = i % 3 === 0 ? C.deepInk : C.grass;
      ctx.lineWidth = 5 + (i % 2);
      ctx.lineCap = 'round';
      ctx.beginPath();
      ctx.moveTo(x, baseY);
      ctx.quadraticCurveTo(x + sway, baseY - height * .5, x + sway * .7, baseY - height);
      ctx.stroke();
      for (let j = 1; j <= 2; j++) {
        const yy = baseY - height * (j * .28 + .12);
        ctx.beginPath();
        ctx.moveTo(x + sway * .3, yy);
        ctx.quadraticCurveTo(x - 29, yy - 18, x - 37, yy - 42);
        ctx.moveTo(x + sway * .35, yy - 8);
        ctx.quadraticCurveTo(x + 27, yy - 20, x + 36, yy - 45);
        ctx.stroke();
      }
    }
    ctx.restore();
  }

  const drawBike = createPelicanRider({ ctx, C, TAU, LOOP, mod, line, path, circle, ellipse });

  function drawVignette() {
    const vignette = ctx.createRadialGradient(W * .54, H * .48, 280, W * .54, H * .5, 980);
    vignette.addColorStop(.55, 'rgba(16,43,53,0)');
    vignette.addColorStop(1, 'rgba(16,43,53,.18)');
    ctx.fillStyle = vignette;
    ctx.fillRect(0, 0, W, H);
  }

  function draw(time) {
    const t = mod(time, LOOP);
    const p = t / LOOP;
    const cycle = p * TAU;
    const travel = p * 3600;

    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, canvas.width, canvas.height);

    const scale = Math.max(cssWidth / W, cssHeight / H);
    const ox = (cssWidth - W * scale) / 2;
    const oy = (cssHeight - H * scale) / 2;
    ctx.setTransform(dpr * scale, 0, 0, dpr * scale, dpr * ox, dpr * oy);

    drawSky(p, cycle);
    drawSea(p, cycle);
    drawRoad(p, cycle);
    drawBike(p, cycle);
    drawForeground(travel, cycle);
    drawVignette();
  }

  function frame(now) {
    const elapsed = manualTime === null ? (now - startedAt) / 1000 : manualTime;
    try {
      draw(elapsed);
    } catch (error) {
      const report = document.createElement('pre');
      report.id = 'animation-error';
      report.style.cssText = 'position:fixed;left:20px;bottom:20px;z-index:99;max-width:90vw;padding:16px;background:#fff;color:#900;white-space:pre-wrap';
      report.textContent = error && error.stack ? error.stack : String(error);
      document.body.appendChild(report);
      throw error;
    }
    if (manualTime === null) requestAnimationFrame(frame);
  }

  window.pelicanAnimation = {
    setTime(seconds) {
      manualTime = mod(Number(seconds) || 0, LOOP);
      draw(manualTime);
    },
    play() {
      if (manualTime !== null) {
        startedAt = performance.now() - manualTime * 1000;
        manualTime = null;
        requestAnimationFrame(frame);
      }
    },
    get loopDuration() { return LOOP; }
  };

  addEventListener('resize', resize);
  resize();
  frame(performance.now());
})();
