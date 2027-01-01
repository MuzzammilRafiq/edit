// The worker sends little-endian width, height, fit mode and packed BGRA.
// Simple cuts arrive as source pixels. Fit and composite over black on the GPU.
export function compositor(canvas: HTMLCanvasElement) {
  const gl = canvas.getContext('webgl2', {
    alpha: false,
    antialias: false,
    preserveDrawingBuffer: true,
  })
  const render = gl ? gpu(gl) : software(canvas)
  return (packet: ArrayBuffer, width: number, height: number) => {
    const [w, h, fit] = new Uint32Array(packet, 0, 3)
    const pixels = new Uint8Array(packet, 12)
    if (!w || !h || pixels.length !== 4 * w * h) throw Error('Invalid preview frame')
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width
      canvas.height = height
    }
    const scale = fit === 1 ? Math.min(width / w, height / h) : Math.max(width / w, height / h)
    render(pixels, w, h, fit ? (scale * w) / width : 1, fit ? (scale * h) / height : 1)
  }
}

function gpu(gl: WebGL2RenderingContext) {
  const program = gl.createProgram()!
  function shader(type: number, source: string) {
    const shader = gl.createShader(type)!
    gl.shaderSource(shader, source)
    gl.compileShader(shader)
    gl.attachShader(program, shader)
    gl.deleteShader(shader)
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
    uniform sampler2D picture;
    in vec2 uv;
    out vec4 color;
    void main() { color = vec4(texture(picture, uv).bgr, 1.0); }`,
  )
  gl.linkProgram(program)
  if (!gl.getProgramParameter(program, gl.LINK_STATUS))
    throw Error('Cannot initialize preview shaders')
  gl.useProgram(program)
  const extent = gl.getUniformLocation(program, 'extent')
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture())
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  return (pixels: Uint8Array, w: number, h: number, x: number, y: number) => {
    gl.viewport(0, 0, gl.drawingBufferWidth, gl.drawingBufferHeight)
    gl.clear(gl.COLOR_BUFFER_BIT)
    gl.uniform2f(extent, x, y)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, pixels)
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
  }
}

function software(canvas: HTMLCanvasElement) {
  const ctx = canvas.getContext('2d')!
  const source = document.createElement('canvas')
  const tmp = source.getContext('2d')!
  return (pixels: Uint8Array, w: number, h: number, x: number, y: number) => {
    source.width = w
    source.height = h
    const image = tmp.createImageData(w, h)
    for (let i = 0; i < pixels.length; i += 4) {
      image.data[i] = pixels[i + 2]
      image.data[i + 1] = pixels[i + 1]
      image.data[i + 2] = pixels[i]
      image.data[i + 3] = 255
    }
    tmp.putImageData(image, 0, 0)
    const { width, height } = canvas
    ctx.fillRect(0, 0, width, height)
    ctx.drawImage(source, (width * (1 - x)) / 2, (height * (1 - y)) / 2, width * x, height * y)
  }
}
