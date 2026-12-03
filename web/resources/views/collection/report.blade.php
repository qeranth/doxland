@use('App\View\Format')
@use('Illuminate\Support\Facades\Vite')
@extends('layouts.site')

@section('title', __('public.report.collection.title'))
@section('robots', 'noindex, nofollow')

@section('content')
<div class="confirm">
<h2>{{ __('public.report.collection.title') }}</h2>
<p class="target"><a href="{{ route('collection.show', ['id' => $collection->id]) }}"><bdi>{{ Format::cleanTitle($collection->title) }}</bdi></a></p>
@if ($errors->has('pow'))
<x-notice type="error">{{ $errors->first('pow') }}</x-notice>
@endif
<form method="post" action="{{ route('collection.report.store', ['id' => $collection->id]) }}" class="form narrow" @if ($guest) data-pow-scope="report" data-pow-worker="{{ Vite::asset('resources/ts/workers/pow.worker.ts') }}" data-pow-challenge="{{ $challenge?->challenge ?? '' }}" @endif>
@csrf
@include('partials.report-fields')
<p class="hint">{{ __('public.report.collection.hint') }}</p>
<div class="submit">
<x-button :primary="true">{{ __('public.report.submit') }}</x-button>
@if ($guest)
<x-pow :challenge="$challenge" />
@endif
</div>
</form>
</div>
@endsection
