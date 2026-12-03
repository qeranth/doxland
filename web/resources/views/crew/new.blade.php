@extends('layouts.site')
@php
    $crewMine = is_string($already ?? null) && preg_match('/\A[a-z][a-z0-9]{1,4}\z/', $already) === 1 ? $already : null;
@endphp

@section('title', __('community.crews.new_title'))
@section('robots', 'noindex, nofollow')

@section('content')
<div class="panel cm-page">
<h2>{{ __('community.crews.new_title') }}</h2>
@if ($crewMine !== null)
<x-notice type="info">{{ __('community.crews.already') }}@if ($crewMine !== null) <a href="{{ url('/crew/'.$crewMine) }}">[&nbsp;{{ __('community.crews.open') }}&nbsp;]</a>@endif</x-notice>
@else
<p class="hint">{{ __('public.crew.rules') }} <a class="nowrap" href="{{ url('/rules') }}">[&nbsp;{{ __('public.report.rules_link') }}&nbsp;]</a></p>
<form method="post" action="{{ url('/crews/new') }}" class="form narrow">
@csrf
@include('crew.partials.form', ['crewView' => null])
<div class="submit"><x-button :primary="true">{{ __('community.crews.create') }}</x-button></div>
</form>
@endif
</div>
@endsection
