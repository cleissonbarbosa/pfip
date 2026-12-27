"use strict";

// One bevelled glass rib, repeated around three independently moving arcs.
const ribs = 126;
// Tangential position, section scale and normal angle along the bevel.
const bevel = [
  [-1, 0, -1.57], [-.999, .91, -1.55], [-.91, .987, -.87],
  [-.63, .999, -.36], [-.25, 1, -.08], [0, 1, 0],
  [.14, 1, .08], [.45, 1, .19], [.76, .999, .43],
  [.94, .987, .92], [.999, .91, 1.55], [1, 0, 1.57],
];

const vertex = `#version 300 es
layout(location = 0) in vec4 profile;
uniform vec2 motion;
out vec3 color;

const float stepAngle = 6.28318530718 / ${ribs}.0;
const vec3 tint[3] = vec3[3](vec3(.012, .12, .63), vec3(.055, .44, 1.08), vec3(.40, .69, .93));
const vec3 bright[3] = vec3[3](vec3(.05, .49, 1.54), vec3(.12, .93, 1.55), vec3(.83, 1.06, 1.3));
const vec3 low[3] = vec3[3](vec3(.007, .025, .12), vec3(.008, .058, .21), vec3(.027, .088, .21));

float halo(float distance, float width) {
    float d = distance * width;
    float falloff = 1.0 + d * d;
    return 1.0 / (falloff * falloff);
}

// Studio reflections and internal bands of light. Interpolate the final
// color across each facet so the fragment shader stays cheap on mobile.
vec3 shade(vec3 point, vec3 normal, float angle, float spin, int arc) {
    vec3 ray = reflect(vec3(0, 0, -1), normal);
    float diagonal = dot(ray.xy, vec2(.84, .5));
    float edge = 1.0 - abs(profile.z - .999) * .95;
    float side = abs(sin(profile.w));
    float rim = pow(max(0.0, 1.0 - abs(normal.z)), 3.0);
    float p = dot(point.xy, vec2(.72, .8)) / 320.0;
    float r = .4*cos(2.0*angle - 1.6) + .3*cos(3.0*angle + 1.3) + .5;
    float k = .5 + .5*cos(6.0*p - .9 + 2.0*profile.x + spin*.4);
    float band = .6 + .4*cos(13.0*p + .9 + spin);
    float light = .45 - .23*normal.y + .24*k + .25*r + .14*rim + .26*edge - .3*side;
    vec3 base = mix(low[arc], tint[arc], max(0.0, light)*(.16 + .74*r*r));
    float refraction = .24*halo(k-.92, 5.0) + .62*halo(sin(5.6*p + 2.3*profile.x + spin), 4.0)*band;
    base += bright[arc]*refraction*(1.0-.74*side)*(.35+.65*edge);
    float sheen = (1.33-.30*cos(angle*4.0))*edge*(.015+.28*band+.14*r);
    float specular = 1.7*halo(ray.y+.82, 14.0)*(.45+.5*ray.x)
        + 1.15*halo(diagonal-.27, 14.0)*(.5-.44*ray.z)
        + .80*halo(ray.x-.89, 10.0)*(.6+.4*ray.y)
        + .50*halo(ray.y+.3, 9.0)*(.44+.44*ray.x)
        + .58*halo(ray.z-.65, 13.0) + .43*halo(diagonal+.76, 6.0);
    float fresnel = .055 + .93*rim;
    float ridge = (1.6*halo(profile.y+.63, 16.0)+.44*halo(profile.y-.65, 5.0))*(.12+.68*band);
    base = base*(1.0-.42*fresnel) + bright[arc]*(sheen+.16*fresnel)
        + vec3(.91,.98,1.0)*(specular+ridge)*(.20+.65*edge+.54*fresnel);
    base *= (.95-.4*side)*(1.0-.38*halo(profile.y-.16, 9.0)-.33*halo(profile.y+.05, 28.0));
    vec3 lit = 1.0 - exp(-base * vec3(1.18, 1.27, 1.48));
    if (profile.z == 0.0) return mix(lit, vec3(2,21,59)/255.0, .4);
    return profile.z < .93 ? lit * .6 : lit;
}

vec2 direction(float angle) {
    return vec2(cos(angle), sin(angle));
}

void main() {
    float rise = motion.x, split = motion.y;
    float spin = -.34 + .91*rise + .62*split;
    vec2 roll = direction(-.35 - .45*rise + .33*split);
    vec2 pitch = direction(1.15 - .36*rise + .28*split);
    mat2 ringPlane = mat2(roll, vec2(-roll.y, roll.x));
    mat3 camera = mat3(vec3(roll, 0), vec3(ringPlane[1]*pitch.x, pitch.y),
                       vec3(-ringPlane[1]*pitch.y, pitch.x));

    int arc = gl_InstanceID < 53 ? 0 : gl_InstanceID < 94 ? 1 : 2;
    float middle = arc == 0 ? 26.5 : arc == 1 ? 73.5 : 110.0;
    vec2 offset = direction(middle * stepAngle + spin) * (66.0 * split);
    float angle = (float(gl_InstanceID) + .5) * stepAngle + spin;
    vec2 radial = direction(angle);
    vec2 tangent = vec2(-radial.y, radial.x);
    vec2 warp = direction((.52 - .20*split)*sin(2.0*(angle-spin) + .8));
    mat2 twist = mat2(warp, vec2(-warp.y, warp.x));

    // Warp a rounded rectangular section around the ring.
    vec2 e = direction(profile.x);
    e *= step(vec2(.000001), abs(e));
    vec2 section = twist * (vec2(99,55) * (.16*e + .84*sign(e)*pow(abs(e), vec2(.265))));
    vec2 n = normalize(twist * (e / (vec2(.16,.5) +
        vec2(.2226,.275)*pow(abs(e)+1e-7, vec2(-.735)))));
    float width = (224.0 + section.x)*stepAngle*.479;
    vec3 point = camera * vec3(offset + radial*(224.0 + section.x*profile.z)
                              + tangent*(profile.y*width), section.y*profile.z);
    vec3 normal = camera * (vec3(radial*n.x, n.y)*cos(profile.w) + vec3(tangent,0)*sin(profile.w));
    color = shade(point, normal, angle, spin, arc);

    // Orthographic projection in the same 780 × 700 space as the callouts.
    vec2 center = vec2(382,325) + vec2(7,-3)*rise + vec2(-14,7)*split;
    vec2 pixel = center + point.xy * (.98 + .02*rise - .12*split);
    gl_Position = vec4((pixel - vec2(390,350))/vec2(390,-350), -point.z/512.0, 1);
}`;

const fragment = `#version 300 es
precision highp float;
in vec3 color;
out vec4 pixel;
void main() {
    pixel = vec4(color, 1);
}`;

function buildRib(gl, steps) {
  const mesh = gl.createVertexArray();
  gl.bindVertexArray(mesh);
  const vertices = [];
  const indices = [];
  for (let i = 0; i < steps; i++) {
    for (const [j, section] of bevel.entries()) {
      vertices.push(i * 2 * Math.PI / steps, ...section);
      if (j === 0) continue;
      const a = i * bevel.length + j;
      const b = ((i + 1) % steps) * bevel.length + j;
      indices.push(a - 1, a, b, a - 1, b, b - 1);
    }
  }
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(vertices), gl.STATIC_DRAW);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 4, gl.FLOAT, false, 0, 0);
  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, new Uint16Array(indices), gl.STATIC_DRAW);
  return { mesh, count: indices.length };
}

function createOrbit(canvas) {
  const gl = canvas.getContext("webgl2", { alpha: true, antialias: false });
  if (!gl) return null;
  const program = gl.createProgram();
  if (!program) return null;
  for (const [type, source] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) {
    const shader = gl.createShader(type);
    if (!shader) return null;
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    gl.attachShader(program, shader);
    gl.deleteShader(shader);
  }
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
    gl.deleteProgram(program);
    return null;
  }
  gl.useProgram(program);
  const motion = gl.getUniformLocation(program, "motion");
  // Spend the full geometry budget only on still frames.
  const motionRib = buildRib(gl, 24);
  const stillRib = buildRib(gl, 80);
  if (gl.getError() !== gl.NO_ERROR) return null;
  gl.enable(gl.DEPTH_TEST);
  gl.enable(gl.CULL_FACE);
  gl.frontFace(gl.CW); // The projection flips the vertical axis.
  return function draw(rise, split) {
    if (gl.isContextLost()) return false;
    gl.viewport(0, 0, gl.drawingBufferWidth, gl.drawingBufferHeight);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.uniform2f(motion, rise, split);
    const { mesh, count } = rise === 1 && (split === 0 || split === 1) ? stillRib : motionRib;
    gl.bindVertexArray(mesh);
    gl.drawElementsInstanced(gl.TRIANGLES, count, gl.UNSIGNED_SHORT, 0, ribs);
    return true;
  };
}
