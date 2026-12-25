/** Options every request takes. */
export interface RequestOptions {
  headers?: Record<string, unknown>
  signal?: AbortSignal
}

/** What a request results in. Check `error` first, then `data` has its type. */
export type Result<T> =
  | { data: T; error: null; status: number; response: Response }
  | { data: null; error: Failure; status: number; response: Response }

/** An answer with a status other than 2xx. */
export interface Failure {
  status: number
  value: unknown
}

/** A server-sent event. */
export interface ServerEvent {
  event: string
  data: string
  id?: string
}

/** A WebSocket with typed messages. */
export interface Socket<Send, Receive> {
  /** Sends a message, once the connection is open. */
  send(message: Send): void
  /** Calls `handler` for each message. Returns a function that ends this. */
  subscribe(handler: (message: Receive) => void): () => void
  close(code?: number, reason?: string): void
  /** Resolves when the connection is closed. */
  closed: Promise<CloseEvent>
  /** The underlying WebSocket. */
  raw: WebSocket
}

export interface ClientOptions {
  /** Sent with every request, or a function to get them each time. */
  headers?: Record<string, unknown> | (() => Record<string, unknown> | Promise<Record<string, unknown>>)
  /** Other options for `fetch`, such as `credentials`. */
  init?: RequestInit
  /** Replaces the global `fetch`. */
  fetch?: (url: string, init: RequestInit) => Promise<Response>
}

/** Creates a client for the API at `url`, like `https://api.example.com`. */
export function client(url: string, options: ClientOptions = {}): Api {
  const root = url.replace(/\/+$/, '')

  // Property accesses collect the path; `last` may still turn out as a method.
  const node = (path: string, last?: string): any => {
    const full = last === undefined ? path : `${path}/${encodeURIComponent(last)}`
    return new Proxy(() => {}, {
      get: (_, key) => (typeof key === 'symbol' || key === 'then' ? undefined : node(full, key)),
      apply: (_, __, args) => {
        if (last === 'subscribe' && isSocket(path)) return connect(root, path, args[0])
        if (last !== undefined && METHODS.includes(last)) {
          const [body, extra] = last === 'get' || last === 'head' ? [undefined, args[0]] : args
          return send(root, options, last, path, body, extra)
        }
        return param(full, Object.values(args[0])[0])
      },
    })
  }
  const param = (path: string, value: unknown) => {
    const text = String(value)
    // Even when escaped, these would change the path.
    if (text === '' || text === '.' || text === '..') {
      throw new TypeError(`"${text}" cannot be a path parameter`)
    }
    return node(`${path}/${encodeURIComponent(text)}`)
  }
  return node('')
}

const METHODS = ['get', 'post', 'put', 'patch', 'delete', 'head', 'options']

function withQuery(path: string, query: Record<string, unknown> = {}): string {
  const search = new URLSearchParams()
  for (const [key, value] of Object.entries(query)) {
    for (const item of Array.isArray(value) ? value : [value]) {
      if (item !== undefined && item !== null) search.append(key, String(item))
    }
  }
  const text = search.toString()
  return (path || '/') + (text && `?${text}`)
}

async function send(
  root: string,
  options: ClientOptions,
  method: string,
  path: string,
  body: unknown,
  extra: RequestOptions & { query?: Record<string, unknown> } = {},
): Promise<Result<unknown>> {
  const headers = new Headers(options.init?.headers)
  const shared = typeof options.headers === 'function' ? await options.headers() : options.headers
  for (const [key, value] of Object.entries({ ...shared, ...extra.headers })) {
    if (value !== undefined && value !== null) headers.set(key, String(value))
  }
  const [content, type] = encode(body)
  if (type && !headers.has('content-type')) headers.set('content-type', type)
  const init: RequestInit = { ...options.init, method: method.toUpperCase(), headers }
  if (content !== undefined) init.body = content
  if (extra.signal) init.signal = extra.signal

  const response = await (options.fetch ?? fetch)(root + withQuery(path, extra.query), init)
  const status = response.status
  const value = method === 'head' ? null : await decode(response)
  return response.ok
    ? { data: value, error: null, status, response }
    : { data: null, error: { status, value }, status, response }
}

function encode(body: unknown): [BodyInit | undefined, string?] {
  if (body === undefined) return [undefined]
  if (typeof body === 'string') return [body, 'text/plain']
  if (body instanceof Blob || body instanceof ArrayBuffer || ArrayBuffer.isView(body)) {
    return [body as BodyInit, 'application/octet-stream']
  }
  const isFile = (value: unknown): boolean =>
    value instanceof Blob || (Array.isArray(value) && value.some(isFile))
  if (body === null || typeof body !== 'object' || !Object.values(body).some(isFile)) {
    return [JSON.stringify(body), 'application/json']
  }
  const form = new FormData()
  for (const [key, value] of Object.entries(body)) {
    for (const item of Array.isArray(value) ? value : [value]) {
      if (item instanceof Blob) form.append(key, item)
      else if (item !== undefined && item !== null) form.append(key, String(item))
    }
  }
  // The browser sets the type itself, as it has to include the boundary.
  return [form]
}

async function decode(response: Response): Promise<unknown> {
  const type = response.headers.get('content-type')?.split(';')[0]?.trim()
  if (!type || response.status === 204) return null
  if (type === 'text/event-stream') return events(response)
  if (type === 'application/json') return response.json()
  if (type.startsWith('text/')) return response.text()
  return response.blob()
}

async function* events(response: Response): AsyncGenerator<ServerEvent, void, undefined> {
  if (!response.body) return
  const reader = response.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  try {
    while (true) {
      const { done, value } = await reader.read()
      if (done) return
      const blocks = (buffer + decoder.decode(value, { stream: true })).split('\n\n')
      buffer = blocks.pop() ?? ''
      for (const block of blocks) {
        const fields = block.split('\n').map((line) => /^(\w+): ?(.*)$/.exec(line))
        const all = (name: string) => fields.filter((f) => f?.[1] === name).map((f) => f?.[2] ?? '')
        const data = all('data')
        if (!data.length) continue
        const [id] = all('id')
        const event = { event: all('event')[0] ?? 'message', data: data.join('\n') }
        yield id === undefined ? event : { ...event, id }
      }
    }
  } finally {
    await reader.cancel().catch(() => {})
  }
}

const isSocket = (path: string) => SOCKETS.some(([pattern]) => pattern.test(path || '/'))

function connect(
  root: string,
  path: string,
  options: { query?: Record<string, unknown> } = {},
): Socket<unknown, unknown> {
  const [, sendsJson, receivesJson] = SOCKETS.find(([pattern]) => pattern.test(path || '/'))!
  const url = new URL(root + withQuery(path, options.query), (globalThis as any).location?.href)
  url.protocol = url.protocol.replace('http', 'ws')
  const raw = new WebSocket(url)
  const opened = new Promise<void>((resolve) => raw.addEventListener('open', () => resolve()))
  const closed = new Promise<CloseEvent>((resolve) => raw.addEventListener('close', resolve))
  return {
    raw,
    closed,
    send(message) {
      const data = sendsJson ? JSON.stringify(message) : (message as string)
      if (raw.readyState === WebSocket.CONNECTING) void opened.then(() => raw.send(data))
      else raw.send(data)
    },
    subscribe(handler) {
      const listener = ({ data }: MessageEvent) => handler(receivesJson ? JSON.parse(data) : data)
      raw.addEventListener('message', listener)
      return () => raw.removeEventListener('message', listener)
    },
    close: (code, reason) => raw.close(code, reason),
  }
}
