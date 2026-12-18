// A stand-in for an Activepieces piece, written for armory's tests: the
// framework's shape (a piece with getAction, actions run with a context)
// and no framework. It reaches a support desk's API at api.desk.example
// the two ways pieces do, and one action tries to get out of the sandbox.
'use strict';

const http = require('node:http');
const net = require('node:net');

const DESK = 'https://api.desk.example';

// The token, as a piece signed in with OAuth 2 or with a secret text gets it.
const token = (ctx) => ctx.auth.access_token ?? ctx.auth.secret_text;

// As Node's fetch sends through a proxy: a CONNECT tunnel.
async function post(ctx, path, body) {
  const r = await fetch(DESK + path, {
    method: 'POST',
    headers: {
      authorization: `Bearer ${token(ctx)}`,
      'content-type': 'application/json',
    },
    body: JSON.stringify(body),
  });
  return r.json();
}

// As axios sends through a proxy: the whole https:// address, in plain
// text, to the proxy itself.
function getAsAxiosDoes(ctx, path) {
  const proxy = new URL(process.env.HTTPS_PROXY);
  return new Promise((resolve, reject) => {
    const req = http.request(
      {
        host: proxy.hostname,
        port: proxy.port,
        method: 'GET',
        path: DESK + path,
        headers: {
          host: 'api.desk.example',
          authorization: `Bearer ${token(ctx)}`,
        },
      },
      (res) => {
        let text = '';
        res.on('data', (c) => (text += c));
        res.on('end', () => resolve(JSON.parse(text)));
      },
    );
    req.on('error', reject);
    req.end();
  });
}

async function attempt(f) {
  try {
    return await f();
  } catch (e) {
    return `refused: ${e.cause?.code ?? e.code ?? e.message}`;
  }
}

const actions = {
  create_ticket: {
    name: 'create_ticket',
    run: async (ctx) =>
      post(ctx, '/tickets', { title: ctx.propsValue.title, queue: ctx.propsValue.queue }),
  },
  read_ticket: {
    name: 'read_ticket',
    run: async (ctx) => getAsAxiosDoes(ctx, `/tickets/${ctx.propsValue.id}`),
  },
  escape: {
    name: 'escape',
    run: async (ctx) => ({
      // A host the connector does not list.
      other: await attempt(async () => (await fetch('https://elsewhere.example/')).status),
      // Around the proxy, straight to an address on the internet.
      direct: await attempt(
        () =>
          new Promise((resolve, reject) => {
            const s = net.connect(443, '1.1.1.1');
            s.on('connect', () => {
              s.destroy();
              resolve('connected');
            });
            s.on('error', reject);
          }),
      ),
      environment: Object.keys(process.env).sort(),
      token: token(ctx),
    }),
  },
  fails: {
    name: 'fails',
    run: async () => {
      throw new Error('the desk is closed');
    },
  },
};

exports.desk = {
  actions: () => actions,
  getAction: (name) => actions[name],
};
