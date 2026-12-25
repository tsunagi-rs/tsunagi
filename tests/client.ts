// Run by tests/client.rs. The `@ts-expect-error` lines check that wrong usage
// does not compile.
import { client, type Models } from './api'

declare const process: { env: Record<string, string>; exit(code: number): never }

const api = client(process.env.API!, { headers: () => ({ 'x-token': 'shared' }) })

function equal(actual: unknown, expected: unknown) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(`expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`)
  }
}
function data<T>(result: { data: T; error: null } | { data: null; error: unknown }): T {
  if (result.error !== null) throw new Error(JSON.stringify(result.error))
  return result.data as T
}

equal(data(await api.get()), 'root')
equal(data(await api.number.get()), '42')
equal(data(await api.nothing.get()), null)

const user: Models.User = data(await api.users({ id: 7 }).get())
equal(user, { userName: 'user 7', age: null, friends: [] })
equal(data(await api.users({ name: 'a/b ü%' }).hello.get()), 'Hello a/b ü%')
equal(data(await api.users.get.get()), 'a segment called get')
equal(data(await api.users.post({ userName: 'x' })).userName, 'x')

const search = { q: 'a b', tag: ['x', 'y'] }
equal(
  data(await api.search.get({ query: search, headers: { 'x-token': 't' } })),
  't: a b ["x", "y"] None',
)
equal(data(await api.shape.post({ type: 'circle', radius: 1.5 })).type, 'circle')
equal(data(await api.text.post('hi')), 'hi')
equal(data(await api.bytes.post(new Blob(['12345']))), '5')
const file = new File(['abc'], 'a.txt')
equal(data(await api.upload.post({ title: 't', file, more: [file, file] })), 't 3 2')
equal(data(await api['über uns']['a.b'].get()), 'about')

const failed = await api.thing.delete()
equal(failed.error, { status: 418, value: 'teapot' })
// @ts-expect-error a string is not an age
const invalid = await api.users.post({ userName: 'x', age: 'old' })
equal([invalid.status, (invalid.error?.value as any).property], [422, '/age'])

const seen: string[] = []
for await (const event of data(await api.events.get())) {
  seen.push(event.data)
  if (seen.length === 2) break
}
equal(seen, ['0\n!', '1\n!'])

const echo = api.echo({ id: '{1}' }).subscribe()
const messages: string[] = []
await new Promise<void>((resolve) => {
  echo.subscribe((message) => {
    messages.push(message)
    if (messages.length === 2) resolve()
  })
  echo.send('"raw"')
})
equal(messages, ['{1}', '"raw"'])
echo.close()
await echo.closed

const mood = api.mood.subscribe()
const answer = await new Promise<Models.Vec2>((resolve) => {
  mood.subscribe(resolve)
  mood.send('good')
})
equal(answer, { x: 1, y: 0 })
mood.close()

for (const id of ['..', '.', '']) {
  let threw = false
  try {
    api.users({ name: id })
  } catch {
    threw = true
  }
  equal(threw, true)
}

export async function types() {
  // @ts-expect-error there is no such route
  await api.nope.get()
  // @ts-expect-error the query is required
  await api.search.get()
  // @ts-expect-error not a mood
  mood.send('meh')
  // @ts-expect-error the radius is missing
  await api.shape.post({ type: 'circle' })
  const result = await api.users({ id: 1 }).get()
  // @ts-expect-error there may be an error
  result.data.userName
}
process.exit(0)
