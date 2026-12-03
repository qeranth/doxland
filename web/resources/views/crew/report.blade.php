@use('App\View\Crews')
@extends('layouts.site')
@php
    $crewView = Crews::from($crew ?? null);
@endphp

@section('title', __('public.crew.report'))
@section('robots', 'noindex, nofollow')

@section('content')
<div class="confirm">
<h2>{{ __('public.crew.report') }}</h2>
@if ($crewView === null)
<x-empty :text="__('public.crew.gone')" />
@else
<p class="target"><a href="{{ $crewView->url() }}" dir="ltr">{{ $crewView->label() }}</a></p>
<form method="post" action="{{ $crewView->url('/report') }}" class="form narrow">
@csrf
@include('partials.report-fields', ['reasons' => ['spam', 'harassment', 'impersonation', 'inappropriate', 'other']])
<div class="submit"><x-button :primary="true">{{ __('public.report.submit') }}</x-button></div>
</form>
@endif
</div>
@endsection
