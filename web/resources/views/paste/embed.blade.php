@use('App\View\DocumentView')
@use('App\View\Format')
@extends('layouts.embed')
@inject('languageNames', 'App\View\LanguageNames')
@php
    $embedRenderer = new DocumentView($languageNames->resolver(), false, true, null);
    $embedKind = $document?->kind->value ?? $paste->kind?->value;
    $embedLabel = match (true) {
        $document !== null && $document->view === 'code', $embedKind === 'code' => $languageNames->name($document?->codeLang ?? $paste->syntax),
        $embedKind !== null => __('public.kinds.'.$embedKind),
        default => null,
    };
    $embedTruncated = $document !== null ? $document->truncated : ($fallback !== null && $fallback->truncated);
    $embedShown = $document !== null ? $document->shownLines : ($fallback !== null ? count($fallback->lines) : 0);
@endphp

@section('title', Format::title($paste))

@section('content')
<header class="embed-head">
<bdi class="embed-title">{{ Format::title($paste) }}</bdi>
<span><bdi>{{ $paste->ownerName ?? __('public.anonymous') }}</bdi>@if ($embedLabel !== null) · <bdi>{{ $embedLabel }}</bdi>@endif</span>
<a class="embed-link" href="{{ $url }}" target="_blank" rel="noopener noreferrer">[&nbsp;{{ __('common.embed.view') }}&nbsp;]</a>
</header>
@if ($document !== null)
{{ $embedRenderer->render($document) }}
@elseif ($fallback !== null)
{{ $embedRenderer->plain($fallback, $view, $embedKind ?? 'text') }}
@endif
@if ($embedTruncated)
<p class="embed-cut">{{ trans_choice('common.embed.truncated', $embedShown, ['count' => Format::number($embedShown)]) }} <a href="{{ $url }}" target="_blank" rel="noopener noreferrer">[&nbsp;{{ __('common.embed.view') }}&nbsp;]</a></p>
@endif
@endsection
