@use('App\View\Format')
@use('App\View\Picks')
@use('App\View\Rows')
@extends('layouts.site')
@php
    $todayPaste = Picks::paste($pick ?? null);
    $todayScore = data_get($pick ?? null, 'score');
    $todayClosed = ($closed ?? false) === true;
    $todayCandidates = [];
    foreach (Rows::items($candidates ?? []) as $todayCandidate) {
        $candidatePaste = Picks::paste($todayCandidate);
        if ($candidatePaste !== null && count($todayCandidates) < 5) {
            $todayCandidates[] = ['paste' => $candidatePaste, 'score' => data_get($todayCandidate, 'score')];
        }
    }
    $todayNumber = static fn (mixed $score): ?string => is_int($score) || is_float($score) ? Format::number((int) round($score)) : null;
@endphp

@section('title', __('admin.today.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'today'])
<h3>{{ __('admin.today.title') }}</h3>
@if ($todayPaste === null)
<p class="empty-box">{{ __('admin.today.none') }}</p>
@else
<p class="adm-summary"><a href="{{ route('admin.pastes.show', ['id' => $todayPaste->id]) }}" dir="auto"><bdi>{{ Format::title($todayPaste) === '' ? __('public.untitled') : Format::title($todayPaste) }}</bdi></a> · @if ($todayPaste->ownerName !== null)<x-name :user="$todayPaste->ownerRef ?? null" :name="$todayPaste->ownerName" :rank="$todayPaste->ownerRank" context="admin" />@else<span class="meta">{{ __('admin.common.anonymous') }}</span>@endif @if ($todayNumber($todayScore) !== null)· <span class="meta">{{ __('admin.today.score', ['score' => $todayNumber($todayScore)]) }}</span>@endif</p>
@if ($todayClosed)
<p class="hint">{{ __('admin.today.closed') }}</p>
@else
<form method="post" action="{{ url('/admin/today/veto') }}" class="pform">
@csrf
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'veto'])
<div class="after acts"><x-button :danger="true">{{ __('admin.today.veto') }}</x-button></div>
</div>
</form>
@endif
@endif
@if ($todayCandidates !== [])
<h3>{{ __('admin.today.candidates') }}</h3>
<ol class="plist">
@foreach ($todayCandidates as $todayCandidate)
@php($candidate = $todayCandidate)
<li>
<a class="t" href="{{ route('admin.pastes.show', ['id' => $candidate['paste']->id]) }}" dir="auto"><bdi>{{ Format::title($candidate['paste']) === '' ? __('public.untitled') : Format::title($candidate['paste']) }}</bdi></a>
<p class="m"><bdi>@if ($candidate['paste']->ownerName !== null)<x-name :user="$candidate['paste']->ownerRef ?? null" :name="$candidate['paste']->ownerName" :rank="$candidate['paste']->ownerRank" context="admin" />@else{{ __('admin.common.anonymous') }}@endif</bdi> @if ($todayNumber($candidate['score']) !== null)<bdi>{{ __('admin.today.score', ['score' => $todayNumber($candidate['score'])]) }}</bdi>@endif</p>
</li>
@endforeach
</ol>
@endif
</div>
@endsection
