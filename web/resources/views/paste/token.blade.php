@extends('layouts.site')

@section('title', __('public.token.title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'paste-view')

@section('content')
<h2>{{ __('public.token.title') }}</h2>
<div class="ready-block">
<p class="label">{{ __('public.token.link') }}</p>
<code class="secret" id="paste-link" dir="ltr" data-fragment-url="{{ route('paste.show', ['id' => $id]) }}">{{ route('paste.show', ['id' => $id]) }}</code>
<div class="actions"><x-button type="button" :primary="true" data-copy="#paste-link" data-copy-toast="link" hidden><span class="w-set"><span data-label="copy">{{ __('public.token.copy_link') }}</span><span data-label="copied" aria-hidden="true">{{ __('common.feedback.copied') }}</span></span></x-button></div>
@if ($protected)
<p class="key-warning">{{ __('public.token.key_warning') }}</p>
@if ($password ?? false)
<p class="key-warning">{{ __('public.new.password_hint') }}</p>
@endif
<p class="meta" data-keyring-kept hidden>{{ __('public.token.kept') }}</p>
@endif
</div>
@if ($token !== null)
<div class="ready-block">
<p class="label">{{ __('public.token.delete_code') }}</p>
<code class="secret" id="delete-code" dir="ltr">{{ $token }}</code>
<div class="actions"><button type="button" class="linkish" data-copy="#delete-code" data-copy-toast="delete_code" hidden>[&nbsp;<span class="w-set"><span data-label="copy">{{ __('public.token.copy') }}</span><span data-label="copied" aria-hidden="true">{{ __('common.feedback.copied') }}</span></span>&nbsp;]</button></div>
<p class="hint">{{ __('public.token.warning') }}</p>
</div>
@endif
<p><a href="{{ route('paste.show', ['id' => $id]) }}" data-keep-fragment>[&nbsp;{{ __('public.token.view') }}&nbsp;]</a></p>
@endsection
