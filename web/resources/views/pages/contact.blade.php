@use('App\View\Format')
@extends('layouts.site')

@section('title', __('public.contact.title'))

@section('content')
<div class="page">
<h2>{{ __('public.contact.title') }}</h2>
<p>{{ __('public.contact.intro') }}</p>
@if ($email !== null)
<p>{{ __('public.contact.address') }} <a href="mailto:{{ $email }}">{{ $email }}</a></p>
@else
<x-notice type="info">{{ Format::rich('public.contact.unset', ['report' => __('public.actions.report')]) }}</x-notice>
@endif
<h3>{{ __('public.contact.include_title') }}</h3>
<ul>
@foreach (__('public.contact.include') as $item)
<li>{{ $item }}</li>
@endforeach
</ul>
<h3>{{ __('public.contact.expect_title') }}</h3>
@foreach (__('public.contact.expect') as $line)
<p>{{ $line }}</p>
@endforeach
<p>{{ Format::rich('public.contact.report_hint', ['report' => __('public.actions.report')]) }}</p>
</div>
@endsection
