@use('App\View\Format')
@use('Illuminate\Support\Facades\Vite')
@use('Illuminate\Support\HtmlString')
@extends('layouts.site')
@php
    $v2 = $paste->encrypted && $paste->e2e !== null;
    $photoAtt = ($target ?? null) === 'photo' && is_string($att ?? null) && preg_match('/\A[0-9a-f]{32}\z/', $att) === 1 ? $att : null;
    $canAttach = $photoAtt === null && ($attachable ?? false) === true && $v2 && ($envelope ?? null) !== null && ($commentId === null || ($commentEnvelope ?? null) !== null);
    $photoIsland = ($photosIsland ?? null) instanceof HtmlString ? $photosIsland : null;
    $photoAttach = $photoAtt !== null && $paste->encrypted && $photoIsland !== null && ($envelope ?? null) !== null;
    $reportTitle = match (true) {
        $photoAtt !== null => __('public.report.photo_title'),
        $commentId !== null => __('public.report.title_comment'),
        default => __('public.report.title'),
    };
@endphp

@section('title', $reportTitle)
@section('robots', 'noindex, nofollow')

@section('modules', 'paste-view')

@section('content')
<div class="confirm">
<h2>{{ $reportTitle }}</h2>
<p class="target"><a href="{{ route('paste.show', ['id' => $paste->id]) }}" @if ($paste->encrypted) data-keep-fragment @endif>@if ($paste->encrypted)<bdi data-e2e-title>{{ __('public.e2e.untitled_wait') }}</bdi>@else<bdi>{{ Format::title($paste) }}</bdi>@endif</a></p>
@foreach (['pow', 'review_token'] as $reportError)
@if ($errors->has($reportError))
<x-notice type="error">{{ $errors->first($reportError) }}</x-notice>
@endif
@endforeach
<form method="post" action="{{ $photoAtt !== null ? route('photo.report.store', ['id' => $paste->id, 'att' => $photoAtt]) : route('paste.report.store', ['id' => $paste->id]) }}" class="form narrow" @if ($paste->encrypted) data-keep-fragment @endif @if ($guest) data-pow-scope="report" data-pow-worker="{{ Vite::asset('resources/ts/workers/pow.worker.ts') }}" data-pow-challenge="{{ $challenge?->challenge ?? '' }}" @endif>
@csrf
@if ($commentId !== null)
<input type="hidden" name="comment_id" value="{{ $commentId }}">
@endif
@include('partials.report-fields')
@if ($canAttach)
<input type="hidden" name="review_token" value="" data-e2e-review-token>
<div class="e2e-attach" data-e2e-attach hidden>
<label class="check"><input type="checkbox" data-e2e-attach-toggle aria-describedby="attach-hint">{{ __('public.report.let_moderators') }}</label>
<p class="hint" id="attach-hint">{{ __('public.report.let_moderators_hint') }}</p>
<p class="hint" data-e2e-attach-status role="status" aria-live="polite"></p>
</div>
<script type="application/json" id="doxland-e2e-envelope">{{ $envelope }}</script>
@if ($commentId !== null)
<script type="application/json" id="doxland-e2e-comment">{{ $commentEnvelope }}</script>
@endif
@elseif ($photoAttach)
<input type="hidden" name="review_token" value="" data-photo-review-token>
<div class="e2e-attach" data-photo-attach data-att="{{ $photoAtt }}" hidden>
<label class="check"><input type="checkbox" checked data-photo-attach-toggle aria-describedby="photo-attach-hint">{{ __('public.report.photo_key') }}</label>
<p class="hint" id="photo-attach-hint">{{ __('public.report.photo_key_hint') }}</p>
<p class="hint" data-photo-attach-status role="status" aria-live="polite"></p>
</div>
<script type="application/json" id="doxland-e2e-envelope">{{ $envelope }}</script>
<script type="application/json" id="doxland-photos">{{ $photoIsland }}</script>
@elseif ($paste->encrypted)
<p class="hint">{{ __('public.report.attach.unavailable') }}</p>
@endif
<div class="submit">
<x-button :primary="true">{{ __('public.report.submit') }}</x-button>
@if ($guest)
<x-pow :challenge="$challenge" />
@endif
</div>
</form>
</div>
@endsection
