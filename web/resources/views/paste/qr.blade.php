@use('App\View\Format')
@extends('layouts.site')

@section('title', __('public.share.title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'paste-view')

@section('content')
<h2>{{ __('public.share.title') }}</h2>
<p class="share-title"><a href="{{ route('paste.show', ['id' => $paste->id]) }}" data-keep-fragment>@if ($paste->encrypted)<bdi data-e2e-title>{{ __('public.e2e.untitled_wait') }}</bdi>@else<bdi>{{ Format::title($paste) }}</bdi>@endif</a></p>
<code class="secret" id="share-url" dir="ltr" @if ($paste->encrypted) data-qr-url @endif>{{ $url }}</code>
<div class="actions"><x-button type="button" :primary="true" data-copy="#share-url" data-copy-toast="link" hidden><span class="w-set"><span data-label="copy">{{ __('public.share.copy') }}</span><span data-label="copied" aria-hidden="true">{{ __('common.feedback.copied') }}</span></span></x-button></div>
@if ($paste->encrypted)
<p class="hint" data-qr-url-hint>{{ __('public.share.e2e_link') }}</p>
@endif
@if (! $clientQr && $unicode !== null && $ascii !== null)
<p>{{ __('public.share.scan') }}</p>
<figure class="qr-box"><pre class="qr" dir="ltr" role="img" aria-label="{{ __('public.qr.label') }}">{{ $unicode }}</pre></figure>
@else
<div data-qr-client data-paste-id="{{ $paste->id }}">
<p class="meta" data-qr-status role="status" aria-live="polite">{{ __('public.qr.needs_key') }}</p>
<noscript><p class="notice notice-info">[*] {{ __('public.qr.nojs') }}</p></noscript>
<div class="qr-codes" data-qr-codes hidden>
<figure class="qr-box"><pre class="qr" dir="ltr" role="img" aria-label="{{ __('public.qr.label') }}" data-qr-unicode></pre></figure>
<figure class="qr-box"><pre class="qr qr-ascii" dir="ltr" aria-hidden="true" data-qr-ascii></pre><figcaption class="meta">{{ __('public.qr.as_text') }}</figcaption></figure>
</div>
<p class="hint">{{ __('public.qr.e2e_hint') }}</p>
<div class="actions"><button type="button" class="linkish" data-qr-download hidden>[&nbsp;{{ __('public.qr.download') }}&nbsp;]</button></div>
</div>
@endif
<details class="more disclose">
<summary>[&nbsp;{{ __('public.share.more') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body">
@if ($embeddable && $snippet !== null)
<h3>{{ __('public.share.embed') }}</h3>
<p class="hint">{{ __('public.share.embed_hint') }}</p>
<label for="embed-code" class="sr-only">{{ __('public.share.embed') }}</label>
<textarea id="embed-code" class="embed-code" dir="ltr" rows="3" readonly spellcheck="false">{{ $snippet }}</textarea>
<div class="actions"><button type="button" class="linkish" data-copy="#embed-code" data-copy-toast="code" hidden>[&nbsp;<span class="w-set"><span data-label="copy">{{ __('public.share.copy_embed') }}</span><span data-label="copied" aria-hidden="true">{{ __('common.feedback.copied') }}</span></span>&nbsp;]</button> <a href="{{ route('paste.embed', ['id' => $paste->id]) }}">[&nbsp;{{ __('public.share.preview') }}&nbsp;]</a></div>
@endif
@if (! $clientQr && $ascii !== null)
<h3>{{ __('public.qr.as_text') }}</h3>
<figure class="qr-box"><pre class="qr qr-ascii" dir="ltr" aria-hidden="true">{{ $ascii }}</pre></figure>
<div class="actions"><a href="{{ route('paste.qr.svg', ['id' => $paste->id]) }}" download>[&nbsp;{{ __('public.qr.download') }}&nbsp;]</a></div>
@endif
<p><a href="{{ route('paste.forks', ['id' => $paste->id]) }}" @if ($paste->encrypted) data-keep-fragment @endif>[&nbsp;{{ __('public.share.forks') }}&nbsp;]</a></p>
</div>
</details>
@endsection
