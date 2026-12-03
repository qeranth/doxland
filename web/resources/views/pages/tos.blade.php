@extends('layouts.site')

@section('title', __('public.tos.title'))

@section('content')
<div class="page">
<h2>{{ __('public.tos.title') }}</h2>
<p class="lead">{{ __('public.tos.intro') }}</p>
<section class="in-short" aria-labelledby="in-short">
<h3 id="in-short">{{ __('public.legal.in_short') }}</h3>
<ul>
@foreach (__('public.tos.short') as $line)
<li>{{ $line }}</li>
@endforeach
</ul>
</section>
@foreach (__('public.tos.sections') as $section)
@include('pages.partials.section', ['section' => $section])
@endforeach
</div>
@endsection
