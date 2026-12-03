@extends('layouts.site')

@section('title', __('public.rules.title'))

@section('content')
<div class="page">
<h2>{{ __('public.rules.title') }}</h2>
<p class="lead">{{ __('public.rules.intro') }}</p>
<section class="in-short" aria-labelledby="in-short">
<h3 id="in-short">{{ __('public.legal.in_short') }}</h3>
<ul>
@foreach (__('public.rules.short') as $line)
<li>{{ $line }}</li>
@endforeach
</ul>
</section>
@foreach (__('public.rules.sections') as $section)
@include('pages.partials.section', ['section' => $section])
@endforeach
</div>
@endsection
