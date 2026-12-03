@use('App\View\DiffTable')
@use('App\View\Format')
@extends('layouts.site')
@php
    $fromLink = $from === $paste->revision ? route('paste.show', ['id' => $paste->id]) : route('paste.revision', ['id' => $paste->id, 'n' => $from]);
    $toLink = $to === $paste->revision ? route('paste.show', ['id' => $paste->id]) : route('paste.revision', ['id' => $paste->id, 'n' => $to]);
@endphp

@section('title', __('public.diff.page_title', ['from' => Format::number($from), 'to' => Format::number($to)]))
@section('robots', 'noindex, nofollow')

@section('modules', 'paste-view')

@section('content')
<h2>{{ __('public.diff.title', ['from' => Format::number($from), 'to' => Format::number($to)]) }}</h2>
<p class="share-title"><a href="{{ route('paste.show', ['id' => $paste->id]) }}" data-keep-fragment>@if ($paste->encrypted)<bdi data-e2e-title>{{ __('public.e2e.untitled_wait') }}</bdi>@else<bdi>{{ Format::title($paste) }}</bdi>@endif</a></p>
<div class="actions">
<a href="{{ $fromLink }}" data-keep-fragment>[&nbsp;{{ __('public.diff.view_revision', ['revision' => Format::number($from)]) }}&nbsp;]</a>
<a href="{{ $toLink }}" data-keep-fragment>[&nbsp;{{ __('public.diff.view_revision', ['revision' => Format::number($to)]) }}&nbsp;]</a>
<a href="{{ route('paste.history', ['id' => $paste->id]) }}" data-keep-fragment>[&nbsp;{{ __('public.actions.history') }}&nbsp;]</a>
</div>
@if ($diff !== null)
<div class="diff-head">
<p class="diff-stats meta"><bdi class="added">{{ trans_choice('public.diff.added', $diff->added, ['count' => Format::number($diff->added)]) }}</bdi> · <bdi class="removed">{{ trans_choice('public.diff.removed', $diff->removed, ['count' => Format::number($diff->removed)]) }}</bdi> · <bdi>{{ trans_choice('public.diff.unchanged', $diff->unchanged, ['count' => Format::number($diff->unchanged)]) }}</bdi></p>
</div>
@if ($diff->identical)
<x-notice type="info">{{ __('public.diff.identical') }}</x-notice>
@else
@if ($diff->mode === 'coarse')
<x-notice type="info">{{ __('public.diff.coarse') }}</x-notice>
@endif
@if ($diff->truncated)
<x-notice type="info">{{ __('public.diff.truncated') }}</x-notice>
@endif
<p class="diff-legend">{{ __('public.diff.legend') }}</p>
<div class="diff">
<div class="code diff-split" dir="ltr" tabindex="0" role="region" aria-label="{{ __('public.diff.region') }}">{{ DiffTable::split($diff) }}</div>
<div class="code diff-unified" dir="ltr" tabindex="0" role="region" aria-label="{{ __('public.diff.region') }}">{{ DiffTable::unified($diff) }}</div>
</div>
@endif
@else
<p class="meta" data-diff-status role="status" aria-live="polite">{{ __('public.diff.encrypted') }}</p>
<noscript><p class="notice notice-info">[*] {{ __('public.diff.nojs') }}</p></noscript>
<form id="e2e-unlock" class="form unlock" data-e2e-unlock hidden>
<div class="field">
<label for="e2e-pass">{{ __('public.e2e.password') }}</label>
<input type="password" id="e2e-pass" autocomplete="off" spellcheck="false" autocapitalize="off" autocorrect="off" maxlength="1024">
</div>
<div class="submit"><x-button :primary="true">{{ __('public.e2e.unlock') }}</x-button></div>
</form>
<div class="diff" data-diff-target @if (($diffWasm ?? null) !== null) data-diff-wasm="{{ $diffWasm }}" @endif></div>
@if (($envelopeA ?? null) !== null && ($envelopeB ?? null) !== null)
<script type="application/json" id="doxland-e2e-envelope-a">{{ $envelopeA }}</script>
<script type="application/json" id="doxland-e2e-envelope-b">{{ $envelopeB }}</script>
@endif
@endif
@endsection
