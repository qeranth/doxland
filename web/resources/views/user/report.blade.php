@use('Illuminate\Support\Facades\Vite')
@extends('layouts.site')

@section('title', __('public.report.title_user'))
@section('robots', 'noindex, nofollow')

@section('content')
<div class="confirm">
<h2>{{ __('public.report.title_user') }}</h2>
<p class="target"><x-name :user="$userRef ?? null" :name="$username" /></p>
@if ($errors->has('pow'))
<x-notice type="error">{{ $errors->first('pow') }}</x-notice>
@endif
<form method="post" action="{{ url('/u/'.$username.'/report') }}" class="form narrow" @if ($guest) data-pow-scope="report" data-pow-worker="{{ Vite::asset('resources/ts/workers/pow.worker.ts') }}" data-pow-challenge="{{ $challenge?->challenge ?? '' }}" @endif>
@csrf
@include('partials.report-fields')
<div class="submit">
<x-button :primary="true">{{ __('public.report.submit') }}</x-button>
@if ($guest)
<x-pow :challenge="$challenge" />
@endif
</div>
</form>
</div>
@endsection
