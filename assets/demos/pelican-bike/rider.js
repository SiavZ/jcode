// Purpose: Draw the bicycle and pelican at a shared wheel, pedal and blink phase.
// Invariants: Bind drawing helpers once and restore the canvas transform after painting the rider.
// Outbound module/file tree:
// assets/demos/pelican-bike/rider.js
// └── external: Canvas 2D [runtime]
// Inbound consuming file tree:
// assets/demos/pelican-bike/rider.js
// ├── assets/demos/pelican-bike/index.html
// └── assets/demos/pelican-bike/pelican.js
'use strict';

const createPelicanRider = ({ ctx, C, TAU, LOOP, mod, line, path, circle, ellipse }) => {
  const lerp = (a, b, t) => a + (b - a) * t;
  const ease = t => t * t * (3 - 2 * t);

  function drawWheel(cx, cy, r, angle) {
    ctx.save();
    ctx.translate(cx, cy);
    ctx.rotate(angle);
    for (let i = 0; i < 18; i++) {
      const a = i * TAU / 18;
      ctx.beginPath();
      ctx.moveTo(0, 0);
      ctx.lineTo(Math.cos(a) * (r - 10), Math.sin(a) * (r - 10));
      ctx.strokeStyle = 'rgba(23,54,66,.5)';
      ctx.lineWidth = 2;
      ctx.stroke();
    }
    ctx.restore();
    circle(cx, cy, r, null, C.deepInk, 11);
    circle(cx, cy, r - 13, null, C.cream, 3);
    circle(cx, cy, 10, C.sun, C.deepInk, 5);
  }

  function drawBike(p, cycle) {
    const gx = 970;
    const gy = 520;
    const wheelAngle = p * TAU * 5;
    const bob = Math.sin(cycle * 9) * 4.5;
    const pedalAngle = p * TAU * 9;
    const rear = { x: -190, y: 175 };
    const front = { x: 190, y: 175 };
    const crank = { x: 10, y: 175 };
    const seatPost = { x: -48, y: 18 };
    const head = { x: 126, y: 22 };

    ctx.save();
    ctx.translate(gx, gy);

    ellipse(0, 302, 352, 28, 'rgba(16,43,53,.14)');
    drawWheel(rear.x, rear.y, 118, wheelAngle);
    drawWheel(front.x, front.y, 118, wheelAngle);

    ctx.strokeStyle = C.coral;
    ctx.lineWidth = 15;
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.beginPath();
    ctx.moveTo(rear.x, rear.y);
    ctx.lineTo(seatPost.x, seatPost.y);
    ctx.lineTo(crank.x, crank.y);
    ctx.lineTo(rear.x, rear.y);
    ctx.lineTo(head.x, head.y);
    ctx.lineTo(crank.x, crank.y);
    ctx.lineTo(front.x, front.y);
    ctx.moveTo(seatPost.x, seatPost.y);
    ctx.lineTo(head.x, head.y);
    ctx.stroke();

    line([[head.x, head.y], [113, -29], [157, -47]], C.deepInk, 10);
    line([[151, -47], [180, -47]], C.deepInk, 9);
    line([[-48, 18], [-73, -18]], C.deepInk, 9);
    line([[-92, -20], [-44, -20]], C.deepInk, 12);

    drawBasket(162, -20, cycle);

    const pedalA = {
      x: crank.x + Math.cos(pedalAngle) * 43,
      y: crank.y + Math.sin(pedalAngle) * 43
    };
    const pedalB = {
      x: crank.x - Math.cos(pedalAngle) * 43,
      y: crank.y - Math.sin(pedalAngle) * 43
    };
    line([[pedalA.x, pedalA.y], [pedalB.x, pedalB.y]], C.deepInk, 6);
    circle(crank.x, crank.y, 24, C.sun, C.deepInk, 6);

    drawScarf(cycle, bob);
    drawLeg({ x: -66, y: -13 + bob }, pedalB, -44, .9);
    drawLeg({ x: -20, y: -4 + bob }, pedalA, 44, 1);
    drawPelican(cycle, bob);

    ctx.restore();
  }

  function drawBasket(x, y, cycle) {
    ctx.save();
    ctx.translate(x, y);
    ctx.strokeStyle = C.deepInk;
    ctx.lineWidth = 4;
    ctx.beginPath();
    ctx.moveTo(-9, 5);
    ctx.quadraticCurveTo(20, -15, 52, 4);
    ctx.stroke();

    ctx.fillStyle = C.gold;
    ctx.strokeStyle = C.deepInk;
    ctx.lineWidth = 5;
    ctx.beginPath();
    ctx.moveTo(-16, 0);
    ctx.lineTo(60, 0);
    ctx.lineTo(48, 55);
    ctx.lineTo(-5, 55);
    ctx.closePath();
    ctx.fill();
    ctx.stroke();

    ctx.globalAlpha = .45;
    for (let yy = 12; yy < 51; yy += 12) line([[-7, yy], [51, yy]], C.deepInk, 2);
    for (let xx = 5; xx < 51; xx += 14) line([[xx, 5], [xx - 4, 51]], C.deepInk, 2);
    ctx.globalAlpha = 1;

    ctx.save();
    ctx.translate(20, 10 + Math.sin(cycle * 4) * 1.5);
    ctx.rotate(-.12);
    ctx.beginPath();
    ctx.ellipse(0, 0, 27, 10, 0, 0, TAU);
    ctx.fillStyle = C.seaDeep;
    ctx.fill();
    ctx.beginPath();
    ctx.moveTo(-24, 0);
    ctx.lineTo(-42, -13);
    ctx.lineTo(-39, 13);
    ctx.closePath();
    ctx.fill();
    circle(16, -2, 2.2, C.cream);
    ctx.restore();

    for (let i = 0; i < 4; i++) {
      const sway = Math.sin(cycle * 3 + i) * 3;
      line([[11 + i * 11, 2], [7 + i * 12 + sway, -30 - i * 5]], C.grass, 3);
      circle(7 + i * 12 + sway, -34 - i * 5, 6, i % 2 ? C.cream : C.coral);
      circle(7 + i * 12 + sway, -34 - i * 5, 2, C.sun);
    }
    ctx.restore();
  }

  function drawLeg(hip, foot, bend, alpha) {
    const midX = (hip.x + foot.x) / 2 + bend;
    const midY = (hip.y + foot.y) / 2 - 10;
    ctx.globalAlpha = alpha;
    ctx.beginPath();
    ctx.moveTo(hip.x, hip.y);
    ctx.quadraticCurveTo(midX, midY, foot.x, foot.y);
    ctx.strokeStyle = '#df8a52';
    ctx.lineWidth = 16;
    ctx.lineCap = 'round';
    ctx.stroke();
    line([[foot.x - 11, foot.y + 4], [foot.x + 24, foot.y + 4]], C.deepInk, 7);
    ctx.globalAlpha = 1;
  }

  function drawScarf(cycle, bob) {
    const lift = Math.sin(cycle * 5) * 8;
    ctx.beginPath();
    ctx.moveTo(8, -151 + bob);
    ctx.bezierCurveTo(-70, -176 + lift + bob, -137, -132 - lift + bob, -219, -171 + bob);
    ctx.bezierCurveTo(-155, -112 - lift + bob, -76, -128 + lift + bob, 13, -119 + bob);
    ctx.closePath();
    path(C.coral, C.deepInk, 6);

    ctx.beginPath();
    ctx.moveTo(-168, -154 + bob);
    ctx.lineTo(-218, -195 + lift + bob);
    ctx.lineTo(-207, -157 + bob);
    ctx.closePath();
    ctx.fillStyle = C.cream;
    ctx.globalAlpha = .75;
    ctx.fill();
    ctx.globalAlpha = 1;
  }

  function drawPelican(cycle, bob) {
    ctx.save();
    ctx.translate(0, bob);
    ctx.rotate(Math.sin(cycle * 9) * .009);

    ctx.beginPath();
    ctx.moveTo(-165, -77);
    ctx.bezierCurveTo(-199, -115, -172, -169, -114, -186);
    ctx.bezierCurveTo(-36, -211, 51, -167, 68, -91);
    ctx.bezierCurveTo(82, -27, 25, 32, -61, 28);
    ctx.bezierCurveTo(-119, 26, -157, -12, -165, -77);
    path(C.paper, C.deepInk, 7);

    ctx.beginPath();
    ctx.moveTo(-157, -73);
    ctx.bezierCurveTo(-139, -18, -76, 10, -13, -4);
    ctx.bezierCurveTo(-77, 38, -157, 11, -166, -53);
    ctx.closePath();
    ctx.fillStyle = '#e7d9ba';
    ctx.globalAlpha = .72;
    ctx.fill();
    ctx.globalAlpha = 1;

    ctx.beginPath();
    ctx.moveTo(-154, -83);
    ctx.lineTo(-220, -101);
    ctx.quadraticCurveTo(-176, -121, -145, -137);
    ctx.closePath();
    path(C.paper, C.deepInk, 6);

    ctx.beginPath();
    ctx.moveTo(-66, -144);
    ctx.bezierCurveTo(-23, -177, 2, -216, -5, -260);
    ctx.bezierCurveTo(-13, -313, 20, -357, 79, -358);
    ctx.bezierCurveTo(133, -360, 158, -324, 143, -280);
    ctx.bezierCurveTo(127, -232, 80, -195, 76, -112);
    ctx.bezierCurveTo(74, -70, 60, -39, 40, -20);
    ctx.bezierCurveTo(25, -88, -4, -134, -66, -144);
    path(C.cream, C.deepInk, 7);

    ctx.beginPath();
    ctx.moveTo(11, -261);
    ctx.bezierCurveTo(31, -222, 74, -200, 87, -159);
    ctx.bezierCurveTo(98, -123, 77, -78, 42, -51);
    ctx.bezierCurveTo(57, -122, 17, -180, 11, -261);
    ctx.fillStyle = '#eadfc6';
    ctx.globalAlpha = .66;
    ctx.fill();
    ctx.globalAlpha = 1;

    ctx.beginPath();
    ctx.moveTo(18, -307);
    ctx.bezierCurveTo(-7, -344, -47, -351, -70, -322);
    ctx.bezierCurveTo(-32, -330, -4, -312, 15, -282);
    ctx.strokeStyle = C.cream;
    ctx.lineWidth = 14;
    ctx.lineCap = 'round';
    ctx.stroke();
    ctx.beginPath();
    ctx.moveTo(26, -329);
    ctx.bezierCurveTo(0, -376, -40, -380, -65, -351);
    ctx.stroke();

    const blinkPulse = Math.max(0, 1 - Math.abs(mod(cycle / TAU * LOOP, 4) - 3.82) / .09);
    const eyeH = lerp(12, 1.6, ease(Math.min(1, blinkPulse)));
    ellipse(91, -316, 14, eyeH + 4, C.sun, 0, C.deepInk, 4.5);
    ellipse(95, -315, 5, Math.max(1.2, eyeH * .45), C.deepInk);
    circle(98, -319, 1.5, C.cream);

    ctx.beginPath();
    ctx.moveTo(126, -309);
    ctx.bezierCurveTo(210, -313, 291, -289, 346, -257);
    ctx.bezierCurveTo(360, -249, 355, -239, 334, -234);
    ctx.bezierCurveTo(247, -211, 173, -219, 121, -239);
    ctx.closePath();
    path('#ee9554', C.deepInk, 7);

    ctx.beginPath();
    ctx.moveTo(122, -239);
    ctx.bezierCurveTo(188, -218, 270, -214, 335, -235);
    ctx.bezierCurveTo(292, -170, 211, -150, 147, -181);
    ctx.bezierCurveTo(127, -192, 118, -211, 122, -239);
    ctx.closePath();
    path(C.apricot, C.deepInk, 7);

    ctx.beginPath();
    ctx.moveTo(159, -214);
    ctx.bezierCurveTo(213, -185, 278, -197, 314, -226);
    ctx.strokeStyle = 'rgba(255,247,223,.52)';
    ctx.lineWidth = 4;
    ctx.lineCap = 'round';
    ctx.stroke();

    const wingLift = Math.sin(cycle * 9) * 7;
    ctx.beginPath();
    ctx.moveTo(-110, -146 + wingLift);
    ctx.bezierCurveTo(-73, -195 + wingLift, 2, -178 + wingLift * .6, 47, -126);
    ctx.bezierCurveTo(81, -88, 121, -63, 159, -51);
    ctx.bezierCurveTo(129, -27, 88, -32, 58, -51);
    ctx.bezierCurveTo(16, -17, -50, -10, -102, -44);
    ctx.bezierCurveTo(-140, -69, -144, -110, -110, -146);
    path(C.cream, C.deepInk, 7);

    ctx.beginPath();
    ctx.moveTo(-93, -113 + wingLift * .55);
    ctx.bezierCurveTo(-34, -66 + wingLift * .35, 18, -65, 65, -82);
    ctx.strokeStyle = '#d4c6aa';
    ctx.lineWidth = 5;
    ctx.lineCap = 'round';
    ctx.stroke();
    ctx.beginPath();
    ctx.moveTo(-93, -82);
    ctx.bezierCurveTo(-39, -40, 8, -43, 48, -57);
    ctx.stroke();

    ctx.beginPath();
    ctx.moveTo(142, -62);
    ctx.quadraticCurveTo(160, -49, 179, -48);
    ctx.strokeStyle = '#df8a52';
    ctx.lineWidth = 10;
    ctx.lineCap = 'round';
    ctx.stroke();
    line([[175, -48], [188, -47]], C.deepInk, 7);

    ctx.beginPath();
    ctx.moveTo(-11, -169);
    ctx.bezierCurveTo(25, -148, 55, -144, 82, -151);
    ctx.lineTo(85, -119);
    ctx.bezierCurveTo(53, -111, 19, -118, -18, -139);
    ctx.closePath();
    path(C.coral, C.deepInk, 5);

    ctx.restore();
  }

  return drawBike;
};
