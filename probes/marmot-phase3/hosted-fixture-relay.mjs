// Hosted sibling of the loopback relay fixture. Only the ephemeral path can
// open this relay. It stores a bounded set of events from this synthetic run.
export class FixtureRelay {
  constructor(state) { this.state = state; }
  fetch(request) {
    if (request.headers.get('Upgrade')?.toLowerCase() !== 'websocket') {
      return this.monitor(request);
    }
    const pair = new globalThis.WebSocketPair();
    this.state.acceptWebSocket(pair[1]);
    return new globalThis.Response(null, {status:101, webSocket:pair[0]});
  }
  async monitor(request) {
    const path = new globalThis.URL(request.url).pathname;
    const match = /\/qualification-monitor-([1-3])$/.exec(path);
    if (!match) return globalThis.Response.json({fixture: true});
    const number = Number(match[1]);
    if (request.method === 'POST') {
      await this.state.storage.put('monitor-slot', number);
      return globalThis.Response.json({slot:number});
    }
    const slot = await this.state.storage.get('monitor-slot');
    return globalThis.Response.json({status:Number(slot) >= number ? 'synthetic_failure' : 'ready'});
  }
  async webSocketMessage(socket, raw) {
    if (typeof raw !== 'string' || raw.length > 2000000) return socket.close(1009, 'fixture frame limit');
    let message;
    try { message = JSON.parse(raw); } catch { return; }
    if (!Array.isArray(message)) return;
    const [type, value, ...filters] = message;
    const send = (frame) => socket.send(JSON.stringify(frame));
    if (type === 'EVENT' && /^[a-f0-9]{64}$/.test(value?.id)) {
      const key = 'event:' + value.id;
      if (!await this.state.storage.get(key)) {
        const count = await this.state.storage.get('count') ?? 0;
        if (count >= 768) return send(['OK', value.id, false, 'fixture capacity']);
        await this.state.storage.put({[key]:value, count:count + 1});
      }
      return send(['OK', value.id, true, '']);
    }
    if (type !== 'REQ' || typeof value !== 'string' || filters.length > 16) return;
    const rows = [...(await this.state.storage.list({prefix:'event:'})).values()];
    const matches = (filter, event) => {
      if (filter.ids && !filter.ids.includes(event.id)) return false;
      if (filter.authors && !filter.authors.includes(event.pubkey)) return false;
      if (filter.kinds && !filter.kinds.includes(event.kind)) return false;
      if (filter.since != null && event.created_at < filter.since) return false;
      if (filter.until != null && event.created_at > filter.until) return false;
      return Object.entries(filter).every(([tag, values]) => !tag.startsWith('#') ||
        event.tags.some(([name, content]) => name === tag.slice(1) && values.includes(content)));
    };
    const found = rows.filter(event => filters.some(filter => matches(filter, event)))
      .sort((a,b) => b.created_at - a.created_at || a.id.localeCompare(b.id));
    const limit = filters.reduce((bound, filter) => Math.min(bound, filter.limit ?? bound), 768);
    for (const event of found.slice(0,limit)) send(['EVENT',value,event]);
    send(['EOSE',value]);
  }
}
export default {
  fetch(request, env) {
    const path = new globalThis.URL(request.url).pathname;
    const base = `/${env.FIXTURE_RELAY_PATH}`;
    if (path !== base && ![1, 2, 3].some(slot => path === `${base}/qualification-monitor-${slot}`)) {
      return new globalThis.Response('not found', {status:404});
    }
    return env.RELAY.getByName('synthetic').fetch(request);
  },
};
