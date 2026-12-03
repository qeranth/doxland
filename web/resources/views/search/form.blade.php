@extends('layouts.site')

@section('title', __('public.search.title'))

@section('content')
<h2>{{ __('public.search.title') }}</h2>
@include('search.box')
<p class="hint">{{ __('public.search.hint') }}</p>
@endsection
