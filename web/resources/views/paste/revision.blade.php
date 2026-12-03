@use('App\View\Format')
@use('App\View\When')
@extends('layouts.site')
@php
    $v2 = $paste->encrypted && $paste->e2e !== null;
    $number = $revision->revision;
    $rawable = $paste->status === 'active' && $paste->visibility === 'public' && ! $paste->hasPassword && ! $paste->encrypted && ! $paste->isEphemeral();
    $revisionTitle = $paste->encrypted ? __('public.e2e.untitled_wait') : Format::cleanTitle($revision->title);
    $revisionLines = $document?->stats->lines ?? $revision->lineCount;
    $revisionShown = $document !== null && $document->view === 'code' ? 'code' : 'text';
    $revisionToggle = null;
    foreach ($paste->encrypted ? [] : $viewSwitch as $revisionSwitch) {
        $revisionOther = $revisionShown === 'code' ? $revisionSwitch['view'] !== 'code' : $revisionSwitch['view'] === 'code';
        if ($revisionToggle === null && ! $revisionSwitch['current'] && $revisionOther) {
            $revisionToggle = $revisionSwitch['url'];
        }
    }
@endphp

@section('title', __('public.revision.page_title', ['revision' => Format::number($number), 'title' => $revisionTitle]))
@section('robots', 'noindex, nofollow')
@if ($canonical !== null)
@section('canonical', $canonical)
@endif

@section('modules', 'paste-view')

@section('content')
<article class="paste" aria-labelledby="paste-title">
<x-notice type="info">{{ __('public.revision.notice', ['revision' => Format::number($number), 'total' => Format::number($paste->revision)]) }} <a href="{{ route('paste.show', ['id' => $paste->id]) }}" data-keep-fragment>[&nbsp;{{ __('public.revision.current') }}&nbsp;]</a> <a href="{{ route('paste.history', ['id' => $paste->id]) }}" data-keep-fragment>[&nbsp;{{ __('public.actions.history') }}&nbsp;]</a></x-notice>
<h2 id="paste-title">@if ($paste->encrypted)<bdi data-e2e-title>{{ $revisionTitle }}</bdi>@else<bdi>{{ $revisionTitle }}</bdi>@endif</h2>
<p class="meta paste-meta"><bdi>@if ($paste->ownerName !== null)<x-name :user="$paste->ownerRef ?? null" :name="$paste->ownerName" :rank="$paste->ownerRank" />@else{{ __('public.meta.by_anonymous') }}@endif</bdi> · <bdi>{{ When::html($revision->createdAt, false, true) }}</bdi>@unless ($paste->encrypted) · <bdi>{{ trans_choice('public.meta.lines', $revisionLines, ['count' => Format::number($revisionLines)]) }}</bdi>@endunless @if ($paste->encrypted)<span data-e2e-meta hidden></span> · <bdi>{{ __('public.meta.encrypted') }}</bdi>@endif @if (! $paste->encrypted && $revision->message !== '') · <bdi class="v-note" dir="auto">"{{ $revision->message }}"</bdi>@endif</p>
@if ($paste->photoCount > 0 && $revision->revision !== $paste->revision)
<p class="hint">{{ __('public.history.photos_current') }}</p>
@endif
@if ($document !== null)
@include('paste.partials.observations', ['document' => $document])
@endif
@if ($envelope !== null)
@include('paste.partials.e2e-view', ['v2' => $v2, 'mode' => $v2 && $revision->e2e !== null ? $revision->e2e->mode : 'v1'])
@else
@include('paste.partials.document', ['lineCount' => $revision->lineCount, 'kind' => null])
@endif
<div class="actions paste-actions" role="group" aria-label="{{ __('public.actions.label') }}">
@if ($copyText !== null)
<button type="button" class="linkish" data-copy="#paste-text" data-copy-toast="text" hidden>[&nbsp;<span class="w-set"><span data-label="copy">{{ __('public.actions.copy') }}</span><span data-label="copied" aria-hidden="true">{{ __('common.feedback.copied') }}</span></span>&nbsp;]</button>
@endif
<a href="{{ route('paste.diff', ['id' => $paste->id, 'a' => $number, 'b' => $paste->revision]) }}" data-keep-fragment>[&nbsp;{{ __('public.revision.diff_current') }}&nbsp;]</a>
@if ($revisionToggle !== null)
<a href="{{ $revisionToggle }}">[&nbsp;{{ $revisionShown === 'code' ? __('public.actions.text_view') : __('public.actions.code_view') }}&nbsp;]</a>
@endif
@if ($rawable)
<a href="{{ url('/raw/'.$paste->id.'/rev/'.$number) }}">[&nbsp;{{ __('public.actions.raw') }}&nbsp;]</a>
@endif
@if ($viewer->canFork)
<form method="post" action="{{ route('paste.fork', ['id' => $paste->id]) }}" @if ($paste->encrypted) data-keep-fragment @endif>@csrf<input type="hidden" name="revision" value="{{ $number }}"><button type="submit" class="linkish">[&nbsp;{{ __('public.revision.fork') }}&nbsp;]</button></form>
@endif
</div>
</article>
@endsection
