// The worker sends little-endian [width, height, fit | (fmt << 8)] and pixels.
// fmt = 0: packed BGRA (4*w*h); fmt = 1: NV12 BT.601 limited (w*h*3/2).
// Simple cuts arrive as source pixels. Fit and composite over black on the GPU.
export function compositor(canvas: HTMLCanvasElement) {
  const gl = canvas.getContext('webgl2', {
    alpha: false,
    antialias: false,
    preserveDrawingBuffer: true,
  })
  const render = gl ? gpu(gl) : software(canvas)
  return (packet: ArrayBuffer, width: number, height: number) => {
    const [w, h, flags] = new Uint32Array(packet, 0, 3)
    const fit = flags & 3
    const fmt = (flags >>> 8) & 0xff
    const pixels = new Uint8Array(packet, 12)
    const expected = fmt === 1 ? (w * h * 3) / 2 : 4 * w * h
    if (!w || !h || pixels.length !== expected) throw Error('Invalid preview frame')
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width
      canvas.height = height
    }
    const scale = fit === 1 ? Math.min(width / w, height / h) : Math.max(width / w, height / h)
    render(pixels, w, h, fmt, fit ? (scale * w) / width : 1, fit ? (scale * h) / height : 1)
  }
}

function gpu(gl: WebGL2RenderingContext) {
  const program = gl.createProgram()!
  function shader(type: number, source: string) {
    const s = gl.createShader(type)!
    gl.shaderSource(s, source)
    gl.compileShader(s)
    gl.attachShader(program, s)
    gl.deleteShader(s)
  }
  shader(
    gl.VERTEX_SHADER,
    `#version 300 es
    uniform vec2 extent;
    out vec2 uv;
    void main() {
      vec2 p = vec2(gl_VertexID & 1, gl_VertexID >> 1);
      uv = vec2(p.x, 1.0-p.y);
      gl_Position = vec4((p*2.0-1.0)*extent, 0.0, 1.0);
    }`,
  )
  shader(
    gl.FRAGMENT_SHADER,
    `#version 300 es
    precision highp float;
    uniform int mode;
    uniform sampler2D tex0;
    uniform sampler2D tex1;
    in vec2 uv;
    out vec4 color;
    void main() {
      if (mode == 1) {
        float y = (texture(tex0, uv).r - 0.0627451) * 1.1643836;
        vec2 c = texture(tex1, uv).rg - vec2(0.5019608);
        float u = c.x * 1.1383929;
        float v = c.y * 1.1383929;
        color = vec4(
          clamp(y + 1.402 * v, 0.0, 1.0),
          clamp(y - 0.344136 * u - 0.714136 * v, 0.0, 1.0),
          clamp(y + 1.772 * u, 0.0, 1.0),
          1.0
        );
      } else {
        color = vec4(texture(tex0, uv).bgr, 1.0);
      }
    }`,
  )
  gl.linkProgram(program)
  if (!gl.getProgramParameter(program, gl.LINK_STATUS))
    throw Error('Cannot initialize preview shaders')
  gl.useProgram(program)
  const extentLoc = gl.getUniformLocation(program, 'extent')
  const modeLoc = gl.getUniformLocation(program, 'mode')
  gl.uniform1i(gl.getUniformLocation(program, 'tex0'), 0)
  gl.uniform1i(gl.getUniformLocation(program, 'tex1'), 1)

  const makeTex = (unit: number) => {
    const tex = gl.createTexture()!
    gl.activeTexture(gl.TEXTURE0 + unit)
    gl.bindTexture(gl.TEXTURE_2D, tex)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
    return tex
  }
  const tex0 = makeTex(0)
  const tex1 = makeTex(1)
  let allocW = 0
  let allocH = 0
  let allocFmt = -1

  return (pixels: Uint8Array, w: number, h: number, fmt: number, x: number, y: number) => {
    gl.viewport(0, 0, gl.drawingBufferWidth, gl.drawingBufferHeight)
    gl.clear(gl.COLOR_BUFFER_BIT)
    gl.uniform2f(extentLoc, x, y)
    gl.uniform1i(modeLoc, fmt)

    const resized = w !== allocW || h !== allocH || fmt !== allocFmt
    if (fmt === 1) {
      const yLen = w * h
      const yPlane = pixels.subarray(0, yLen)
      const uvPlane = pixels.subarray(yLen)
      gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1)
      gl.activeTexture(gl.TEXTURE0)
      gl.bindTexture(gl.TEXTURE_2D, tex0)
      if (resized) {
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, w, h, 0, gl.RED, gl.UNSIGNED_BYTE, yPlane)
      } else {
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, w, h, gl.RED, gl.UNSIGNED_BYTE, yPlane)
      }
      gl.activeTexture(gl.TEXTURE1)
      gl.bindTexture(gl.TEXTURE_2D, tex1)
      if (resized) {
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RG8, w >> 1, h >> 1, 0, gl.RG, gl.UNSIGNED_BYTE, uvPlane)
      } else {
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, w >> 1, h >> 1, gl.RG, gl.UNSIGNED_BYTE, uvPlane)
      }
    } else {
      gl.pixelStorei(gl.UNPACK_ALIGNMENT, 4)
      gl.activeTexture(gl.TEXTURE0)
      gl.bindTexture(gl.TEXTURE_2D, tex0)
      if (resized) {
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, pixels)
      } else {
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, pixels)
      }
    }
    allocW = w
    allocH = h
    allocFmt = fmt
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
  }
}

function software(canvas: HTMLCanvasElement) {
  const ctx = canvas.getContext('2d')!
  const source = document.createElement('canvas')
  const tmp = source.getContext('2d')!
  let image: ImageData | undefined
  return (pixels: Uint8Array, w: number, h: number, fmt: number, x: number, y: number) => {
    if (!image || source.width !== w || source.height !== h) {
      source.width = w
      source.height = h
      image = tmp.createImageData(w, h)
    }
    const out = image.data
    if (fmt === 1) {
      const yLen = w * h
      for (let py = 0; py < h; py++) {
        const yRow = py * w
        const uvRow = yLen + (py >> 1) * w
        for (let px = 0; px < w; px++) {
          const yy = pixels[yRow + px] - 16
          const uvIdx = uvRow + (px & ~1)
          const uu = pixels[uvIdx] - 128
          const vv = pixels[uvIdx + 1] - 128
          const c = yy * 298 + 128
          const o = (yRow + px) << 2
          const r = (c + 409 * vv) >> 8
          const g = (c - 100 * uu - 208 * vv) >> 8
          const b = (c + 516 * uu) >> 8
          out[o] = r < 0 ? 0 : r > 255 ? 255 : r
          out[o + 1] = g < 0 ? 0 : g > 255 ? 255 : g
          out[o + 2] = b < 0 ? 0 : b > 255 ? 255 : b
          out[o + 3] = 255
        }
      }
    } else {
      for (let i = 0; i < pixels.length; i += 4) {
        out[i] = pixels[i + 2]
        out[i + 1] = pixels[i + 1]
        out[i + 2] = pixels[i]
        out[i + 3] = 255
      }
    }
    tmp.putImageData(image, 0, 0)
    const { width, height } = canvas
    ctx.fillRect(0, 0, width, height)
    ctx.drawImage(source, (width * (1 - x)) / 2, (height * (1 - y)) / 2, width * x, height * y)
  }
}
