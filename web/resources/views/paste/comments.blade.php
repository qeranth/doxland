@use('App\View\Format')
@extends('layouts.site')
@php
    $pasteTitle = $paste->encrypted ? __('public.e2e.untitled_wait') : Format::title($paste);
@endphp

@section('title', __('public.comments.page_title', ['title' => $pasteTitle]))
@section('robots', 'noindex, follow')

@section('modules', 'paste-view')

@section('content')
<p class="share-title"><a href="{{ route('paste.show', ['id' => $paste->id]) }}" @if ($paste->encrypted) data-keep-fragment @endif>[&nbsp;{{ __('public.comments.back') }}&nbsp;]</a> @if ($paste->encrypted)<bdi data-e2e-title>{{ $pasteTitle }}</bdi>@else<bdi>{{ $pasteTitle }}</bdi>@endif</p>
@if ($paste->encrypted && $paste->e2e !== null && ($envelope ?? null) !== null)
@include('paste.partials.e2e-view', ['v2' => true, 'mode' => $paste->e2e->mode, 'withContent' => false])
@endif
@include('paste.partials.comments', ['withForm' => false, 'commentsNext' => $next, 'expandThreads' => true, 'continued' => true, 'canReact' => $canReact ?? false])
@endsection
