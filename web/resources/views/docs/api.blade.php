@use('App\View\ScrollBox')
@extends('layouts.site')

@section('title', __('public.api.title'))

@section('content')
<div class="page">
<h2>{{ __('public.api.title') }}</h2>
<p>{{ __('public.api.intro') }}</p>
<p class="meta">{{ __('public.api.base') }} <code dir="ltr">{{ $base }}/api/v1</code> · {{ __('public.api.openapi') }} <a href="{{ url('/api/v1/openapi.yaml') }}">/api/v1/openapi.yaml</a></p>

<h2>{{ __('public.api.endpoints') }}</h2>
<x-table class="cards" :caption="__('public.api.endpoints')">
<thead><tr><th scope="col">{{ __('public.api.col_method') }}</th><th scope="col">{{ __('public.api.col_path') }}</th><th scope="col">{{ __('public.api.col_auth') }}</th><th scope="col">{{ __('public.api.col_what') }}</th></tr></thead>
<tbody>
@foreach ([
    ['GET', '/api/v1/health', 'none', 'health'],
    ['GET', '/api/v1/languages', 'none', 'languages'],
    ['GET', '/api/v1/pow/challenge?scope=paste|report|register', 'none', 'pow'],
    ['POST', '/api/v1/pastes', 'optional', 'create'],
    ['GET', '/api/v1/pastes/{id}', 'optional', 'get'],
    ['POST', '/api/v1/pastes/{id}/unlock', 'optional', 'unlock'],
    ['POST', '/api/v1/pastes/{id}/consume', 'optional', 'consume'],
    ['DELETE', '/api/v1/pastes/{id}', 'owner', 'delete'],
    ['GET', '/api/v1/pastes/{id}/revisions', 'optional', 'revisions'],
    ['GET', '/api/v1/pastes/{id}/revisions/{n}', 'optional', 'revision'],
    ['POST', '/api/v1/pastes/{id}/revisions', 'owner_key', 'edit'],
    ['POST', '/api/v1/pastes/{id}/revisions/{n}/remove', 'owner_key', 'revision_remove'],
    ['GET', '/api/v1/pastes/{id}/diff/{a}/{b}', 'optional', 'diff'],
    ['GET', '/api/v1/pastes/{id}/forks?after=&limit=', 'optional', 'forks'],
    ['GET', '/api/v1/pastes/{id}/e2e/{envelope_id}', 'optional', 'e2e_revision'],
    ['GET', '/api/v1/pastes?kind=&after=&limit=', 'optional', 'list'],
    ['GET', '/api/v1/me/pastes?after=&limit=', 'key', 'mine'],
    ['GET', '/api/v1/collections/{id}?page=', 'optional', 'collection'],
    ['GET', '/api/v1/trending?limit=', 'none', 'trending'],
    ['GET', '/api/v1/stats', 'none', 'stats'],
    ['GET', '/api/v1/openapi.yaml', 'none', 'openapi'],
    ['GET', '/raw/{id}', 'optional', 'raw'],
    ['GET', '/raw/{id}/rev/{n}', 'optional', 'raw_revision'],
] as [$method, $path, $auth, $what])
<tr><td class="nowrap" data-label="{{ __('public.api.col_method') }}">{{ $method }}</td><td data-label="{{ __('public.api.col_path') }}"><code dir="ltr">{{ $path }}</code></td><td class="nowrap" data-label="{{ __('public.api.col_auth') }}">{{ __('public.api.auth.'.$auth) }}</td><td data-label="{{ __('public.api.col_what') }}">{{ __('public.api.what.'.$what) }}</td></tr>
@endforeach
</tbody>
</x-table>

<h2>{{ __('public.api.keys_title') }}</h2>
@foreach (__('public.api.keys') as $line)
<p>{{ $line }}</p>
@endforeach
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>Authorization: Bearer doxland_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx</pre>

<h2>{{ __('public.api.create_title') }}</h2>
<p>{{ __('public.api.create_text') }}</p>
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>curl -sS -X POST {{ $base }}/api/v1/pastes \
  -H 'Authorization: Bearer doxland_...' \
  -H 'Content-Type: application/json' \
  --data '{"title":"saturday","content":"compost for the beds\nbring the wheelbarrow\n","display":"auto","syntax":"auto","expiry":"1d","visibility":"unlisted","burn_after_read":false,"password":null,"encrypted":false,"comments_enabled":true,"pow":null}'</pre>
<x-table class="cards" :caption="__('public.api.fields_title')">
<thead><tr><th scope="col">{{ __('public.api.col_field') }}</th><th scope="col">{{ __('public.api.col_rule') }}</th></tr></thead>
<tbody>
@foreach (['title', 'content', 'display', 'syntax', 'expiry', 'visibility', 'burn_after_read', 'max_views', 'password', 'encrypted', 'comments_enabled', 'fork_of', 'e2e', 'pow'] as $field)
<tr><td class="nowrap" data-label="{{ __('public.api.col_field') }}"><code dir="ltr">{{ $field }}</code></td><td data-label="{{ __('public.api.col_rule') }}">{{ __('public.api.fields.'.$field) }}</td></tr>
@endforeach
</tbody>
</x-table>
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>{"paste":{"id":"Ab3dE5gH9jK1","title":"saturday","author":"alice_01","syntax":"text","display":"auto","kind":"text","lang":"en","dir":"ltr","visibility":"unlisted",...,"url":"{{ $base }}/p/Ab3dE5gH9jK1","raw_url":"{{ $base }}/raw/Ab3dE5gH9jK1"},"delete_token":null}</pre>

<h2>{{ __('public.api.edit_title') }}</h2>
@foreach (__('public.api.edit') as $line)
<p>{{ $line }}</p>
@endforeach
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>curl -sS -X POST {{ $base }}/api/v1/pastes/Ab3dE5gH9jK1/revisions   -H 'Authorization: Bearer doxland_...'   -H 'Content-Type: application/json'   --data '{"base_revision":3,"content":"listen 127.0.0.1:8080;
","message":"fix the listen line"}'
{"paste":{"id":"Ab3dE5gH9jK1","revision":4,...},"revision":{"revision":4,"changes":["content"],...},"detection":null}
409 {"error":{"code":"revision_conflict",...},"paste":{"revision":5,...}}</pre>

<h2>{{ __('public.api.views_title') }}</h2>
@foreach (__('public.api.views') as $line)
<p>{{ $line }}</p>
@endforeach
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>POST {{ $base }}/api/v1/pastes/Ab3dE5gH9jK1/consume  {"password":null,"grant":null}
{"paste":{...,"max_views":3,"views_left":2},"content":"...","grant":{"token":"vg1....","expires_at":"2026-11-01T10:01:00Z","views_left":2}}</pre>

<h2>{{ __('public.api.pow_title') }}</h2>
@foreach (__('public.api.pow') as $line)
<p>{{ $line }}</p>
@endforeach
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>GET {{ $base }}/api/v1/pow/challenge?scope=paste
{"challenge":"v1.paste.18.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.AeTd...","bits":18,"expires_at":"2026-10-31T09:10:00Z"}

nonce = 0, 1, 2, ... until SHA-256(challenge + ":" + nonce) starts with 18 zero bits
"pow": {"challenge": "v1.paste.18....", "nonce": "11376"}</pre>

<h2>{{ __('public.api.limits_title') }}</h2>
<p>{{ __('public.api.limits_text') }}</p>
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>RateLimit-Policy: "paste_create";q=20;w=3600
RateLimit: "paste_create";r=4;t=180
Retry-After: 180</pre>

<h2>{{ __('public.api.errors_title') }}</h2>
<p>{{ __('public.api.errors_text') }}</p>
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>{"error":{"code":"validation_failed","message":"The request is invalid.","fields":{"title":["too_long"]}}}</pre>
<x-table class="cards" :caption="__('public.api.errors_title')">
<thead><tr><th scope="col" class="num shrink">{{ __('public.api.col_status') }}</th><th scope="col">{{ __('public.api.col_codes') }}</th></tr></thead>
<tbody>
@foreach ([
    ['400', 'bad_request, invalid_json, invalid_cursor'],
    ['401', 'unauthorized'],
    ['403', 'forbidden, banned, password_required, password_invalid, delete_token_invalid'],
    ['404', 'not_found'],
    ['409', 'burn_confirmation_required, view_confirmation_required, not_burn_after_read, not_password_protected, revision_conflict, no_change, not_editable, not_forkable, not_diffable, limit_reached'],
    ['410', 'gone (reasons: expired, burned, view_limit, owner, token, purged, revision_removed)'],
    ['413', 'payload_too_large'],
    ['422', 'validation_failed, pow_invalid'],
    ['429', 'rate_limited'],
    ['503', 'overloaded, unavailable'],
    ['504', 'timeout'],
    ['451', 'blocked_content'],
] as [$status, $codes])
<tr><td class="num shrink" data-label="{{ __('public.api.col_status') }}">{{ $status }}</td><td data-label="{{ __('public.api.col_codes') }}"><code dir="ltr">{{ $codes }}</code></td></tr>
@endforeach
</tbody>
</x-table>

<h2>{{ __('public.api.raw_title') }}</h2>
@foreach (__('public.api.raw') as $line)
<p>{{ $line }}</p>
@endforeach
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>curl -sS {{ $base }}/raw/Ab3dE5gH9jK1</pre>

<h2>{{ __('public.api.e2e_title') }}</h2>
<p>{{ __('public.api.e2e_text') }}</p>
</div>
@endsection
