@use('App\View\ScrollBox')
@extends('layouts.site')

@section('title', __('public.cli.title'))

@section('content')
<div class="page">
<h2>{{ __('public.cli.title') }}</h2>
<p>{{ __('public.cli.intro') }}</p>

<h2>{{ __('public.cli.install_title') }}</h2>
<p>{{ __('public.cli.install_text') }}</p>
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>cd cli
go build -trimpath -o doxland ./cmd/doxland</pre>

<h2>{{ __('public.cli.usage_title') }}</h2>
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>doxland [--url URL] [--json] COMMAND [flags]</pre>
<x-table class="cards" :caption="__('public.cli.commands_title')">
<thead><tr><th scope="col">{{ __('public.cli.col_command') }}</th><th scope="col">{{ __('public.cli.col_meaning') }}</th></tr></thead>
<tbody>
@foreach ([
    'paste [FILE...]' => 'paste',
    'get URL|ID [--rev N] [--info] [--as text|code] [--width N]' => 'get',
    'edit URL|ID|- [FILE]' => 'edit',
    'history URL|ID|-' => 'history',
    'diff URL|ID|- A B' => 'diff',
    'fork URL|ID|- [FILE]' => 'fork',
    'revision remove URL|ID|- N' => 'revision_remove',
    'delete URL|ID' => 'delete',
    'list [--kind KIND]' => 'list',
    'trending [--limit N]' => 'trending',
    'stats' => 'stats',
    'qr URL|-' => 'qr',
    'verify-site URL' => 'verify_site',
    'langs' => 'langs',
    'config' => 'config',
    'version, help' => 'help',
] as $command => $key)
<tr><td class="nowrap" data-label="{{ __('public.cli.col_command') }}"><code dir="ltr">{{ $command }}</code></td><td data-label="{{ __('public.cli.col_meaning') }}">{{ __('public.cli.commands.'.$key) }}</td></tr>
@endforeach
</tbody>
</x-table>

<h3>{{ __('public.cli.paste_flags_title') }}</h3>
<x-table class="cards" :caption="__('public.cli.paste_flags_title')">
<thead><tr><th scope="col">{{ __('public.cli.col_flag') }}</th><th scope="col">{{ __('public.cli.col_meaning') }}</th></tr></thead>
<tbody>
@foreach (['--title T' => 'title', '--display D' => 'display', '--syntax S|auto' => 'syntax', '--expire E' => 'expire', '--visibility V' => 'visibility', '--burn' => 'burn', '--views N' => 'views', '--comments=false' => 'comments', '--password' => 'password', '--password-stdin' => 'password_stdin', '--encrypt' => 'encrypt', '--passphrase' => 'passphrase', '--passphrase-stdin' => 'passphrase_stdin', '--no-pow' => 'no_pow'] as $flag => $key)
<tr><td class="nowrap" data-label="{{ __('public.cli.col_flag') }}"><code dir="ltr">{{ $flag }}</code></td><td data-label="{{ __('public.cli.col_meaning') }}">{{ __('public.cli.paste_flags.'.$key) }}</td></tr>
@endforeach
</tbody>
</x-table>

<h3>{{ __('public.cli.edit_flags_title') }}</h3>
<x-table class="cards" :caption="__('public.cli.edit_flags_title')">
<thead><tr><th scope="col">{{ __('public.cli.col_flag') }}</th><th scope="col">{{ __('public.cli.col_meaning') }}</th></tr></thead>
<tbody>
@foreach (['--title T' => 'title', '--display D' => 'display', '--syntax S|auto' => 'syntax', '--visibility V' => 'visibility', '--expire E|keep' => 'expire', '--message M' => 'message', '--rev N' => 'rev'] as $flag => $key)
<tr><td class="nowrap" data-label="{{ __('public.cli.col_flag') }}"><code dir="ltr">{{ $flag }}</code></td><td data-label="{{ __('public.cli.col_meaning') }}">{{ __('public.cli.edit_flags.'.$key) }}</td></tr>
@endforeach
</tbody>
</x-table>

<h2>{{ __('public.cli.config_title') }}</h2>
<x-table class="cards" :caption="__('public.cli.config_title')">
<thead><tr><th scope="col">{{ __('public.cli.col_var') }}</th><th scope="col">{{ __('public.cli.col_meaning') }}</th></tr></thead>
<tbody>
<tr><td class="nowrap" data-label="{{ __('public.cli.col_var') }}"><code dir="ltr">DOXLAND_URL</code></td><td data-label="{{ __('public.cli.col_meaning') }}">{{ __('public.cli.var_url', ['default' => $base]) }}</td></tr>
<tr><td class="nowrap" data-label="{{ __('public.cli.col_var') }}"><code dir="ltr">DOXLAND_API_KEY</code></td><td data-label="{{ __('public.cli.col_meaning') }}">{{ __('public.cli.var_key') }}</td></tr>
<tr><td class="nowrap" data-label="{{ __('public.cli.col_var') }}"><code dir="ltr">DOXLAND_DELETE_TOKEN</code></td><td data-label="{{ __('public.cli.col_meaning') }}">{{ __('public.cli.var_token') }}</td></tr>
</tbody>
</x-table>

<h2>{{ __('public.cli.examples_title') }}</h2>
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>echo 'hello' | doxland paste
doxland paste --title 'garden notes' notes.txt
doxland paste --title 'nginx notes' --syntax bash --expire 1w notes.conf
doxland paste --display text letter.txt
doxland get --info Ab3dE5gH9jK1
doxland get --as text --width 72 Ab3dE5gH9jK1
doxland paste --visibility unlisted --burn secret.txt
doxland paste --encrypt notes.txt
printf '%s\n' 'correct horse' | doxland paste --passphrase-stdin notes.txt
doxland get '{{ $base }}/p/Ab3dE5gH9jK1#k2=...'
doxland paste --views 3 --syntax auto notes.txt
doxland edit --message 'fix the listen line' Ab3dE5gH9jK1 notes.conf
doxland history Ab3dE5gH9jK1
doxland diff Ab3dE5gH9jK1 2 3
doxland fork --rev 2 Ab3dE5gH9jK1
doxland qr '{{ $base }}/p/Ab3dE5gH9jK1'
doxland verify-site {{ $base }}
printf '%s\n' 'dlt_...' | doxland delete --token-stdin Ab3dE5gH9jK1
doxland --json list --public --limit 20
doxland list --public --kind log</pre>

<h2>{{ __('public.cli.exit_title') }}</h2>
<x-table class="cards" :caption="__('public.cli.exit_title')">
<thead><tr><th scope="col" class="num shrink">{{ __('public.cli.col_code') }}</th><th scope="col">{{ __('public.cli.col_meaning') }}</th></tr></thead>
<tbody>
@foreach (range(0, 8) as $code)
<tr><td class="num shrink" data-label="{{ __('public.cli.col_code') }}">{{ $code }}</td><td data-label="{{ __('public.cli.col_meaning') }}">{{ __('public.cli.exit.'.$code) }}</td></tr>
@endforeach
</tbody>
</x-table>

<h2>{{ __('public.cli.notes_title') }}</h2>
<ul>
@foreach (__('public.cli.notes') as $line)
<li>{{ $line }}</li>
@endforeach
</ul>
</div>
@endsection
