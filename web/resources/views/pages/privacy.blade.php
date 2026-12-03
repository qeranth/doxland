@extends('layouts.site')

@section('title', __('public.privacy.title'))

@section('content')
<div class="page">
<h2>{{ __('public.privacy.title') }}</h2>
<p class="lead">{{ __('public.privacy.intro') }}</p>
<section class="in-short" aria-labelledby="in-short">
<h3 id="in-short">{{ __('public.legal.in_short') }}</h3>
<ul>
@foreach (__('public.privacy.short') as $line)
<li>{{ $line }}</li>
@endforeach
</ul>
</section>
@foreach (__('public.privacy.sections') as $section)
@include('pages.partials.section', ['section' => $section])
@endforeach
<h3>{{ __('public.photos.title') }}</h3>
<p>{{ __('public.legal.privacy.photos') }}</p>
<h3>{{ __('community.messages.title') }}</h3>
<p>{{ __('public.legal.privacy.messages') }}</p>
<h3>{{ __('community.settings.rows.crew') }}</h3>
<p>{{ __('public.legal.privacy.crews') }}</p>
<h3>{{ __('community.friends.title') }}</h3>
<p>{{ __('public.legal.privacy.friends') }}</p>
<h3>{{ __('public.privacy.navigation_title') }}</h3>
<p>{{ __('public.legal.privacy.navigation') }}</p>
</div>
@endsection
