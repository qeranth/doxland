@use('App\View\Format')
@use('App\View\ScrollBox')
@extends('layouts.site')

@section('title', __('public.verify.title'))

@section('modules', 'verify')

@section('content')
<div class="page">
<h2>{{ __('public.verify.title') }}</h2>
<p>{{ __('public.verify.intro') }}</p>
@if ($manifest === null)
<x-notice type="error">{{ __('public.verify.missing') }}</x-notice>
@else
<x-table :caption="__('public.verify.build')" :scroll="true">
<tbody>
<tr><th scope="row">{{ __('public.verify.version') }}</th><td><code dir="ltr">{{ $manifest->version }}</code></td></tr>
<tr><th scope="row">{{ __('public.verify.commit') }}</th><td><code class="verify-digest" dir="ltr">{{ $manifest->commit }}</code></td></tr>
<tr><th scope="row">{{ __('public.verify.built') }}</th><td>{{ Format::timeTag($manifest->builtAt) }}</td></tr>
<tr><th scope="row">{{ __('public.verify.digest') }}</th><td><code class="verify-digest" id="verify-digest" dir="ltr">{{ $manifest->digest }}</code> @if ($digestValid)<span class="notice-ok nowrap">[&nbsp;{{ __('public.verify.digest_ok') }}&nbsp;]</span>@else<span class="tag-danger">[&nbsp;{{ __('public.verify.digest_bad') }}&nbsp;]</span>@endif</td></tr>
@if (($onionHost ?? null) !== null)
<tr><th scope="row">{{ __('public.verify.onion') }}</th><td><code class="wrap-any" dir="ltr">{{ $onionHost }}</code> <a href="{{ route('onion') }}">[&nbsp;{{ __('common.footer.onion') }}&nbsp;]</a></td></tr>
@endif
</tbody>
</x-table>
<p class="notice notice-info" data-verify-status role="status" aria-live="polite">[*] {{ __('public.verify.pending') }}</p>
<noscript><p class="notice notice-error">[!] {{ __('public.verify.nojs') }}</p></noscript>
<h3>{{ __('public.verify.assets') }}</h3>
<x-table :caption="__('public.verify.assets')" :scroll="true" class="cards" data-verify-assets>
<thead>
<tr>
<th scope="col">{{ __('public.verify.columns.path') }}</th>
<th scope="col">{{ __('public.verify.columns.sha256') }}</th>
<th scope="col" class="shrink">{{ __('public.verify.columns.result') }}</th>
</tr>
</thead>
<tbody>
@foreach ($assets as $path => $asset)
<tr data-verify-path="{{ $path }}" data-sha256="{{ $asset['sha256'] }}" data-sri="{{ $asset['sri'] }}">
<td data-label="{{ __('public.verify.columns.path') }}"><span class="v"><code class="wrap-any" dir="ltr">{{ $path }}</code></span></td>
<td data-label="{{ __('public.verify.columns.sha256') }}"><span class="v"><code class="wrap-any" dir="ltr">{{ $asset['sha256'] }}</code></span></td>
<td class="nowrap" data-label="{{ __('public.verify.columns.result') }}"><span class="v" data-verify-result>[&nbsp;{{ __('public.verify.unchecked') }}&nbsp;]</span></td>
</tr>
@endforeach
</tbody>
</x-table>
<h3>{{ __('public.verify.page_title') }}</h3>
<p>{{ __('public.verify.page_text') }}</p>
<ul class="list" data-verify-page dir="ltr"></ul>
<h3>{{ __('public.verify.reproduce_title') }}</h3>
<p>{{ __('public.verify.reproduce_text') }}</p>
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>git checkout {{ $manifest->commit }}
make client-reproduce
sha256sum -c &lt;(jq -r '.assets[] | "\(.sha256)  web/public\(.path)"' web/public/build/integrity.json)</pre>
<p>{{ __('public.verify.cli_text') }}</p>
<pre class="sample" dir="ltr"{{ ScrollBox::attrs() }}>doxland verify-site {{ url('/') }}</pre>
<p class="hint">{{ __('public.verify.limits') }}</p>
@endif
</div>
@endsection
