@use('App\View\Format')
<h4>{{ __('admin.users.channel.title') }}</h4>
@if ($channelRestriction === null)
<p class="meta">{{ __('admin.users.channel.none') }}</p>
@else
<x-table :caption="__('admin.users.channel.title')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.users.channel.restricted') }}</th><td><span class="tag-danger">{{ __('admin.users.channel.restricted_state') }}</span> {{ Format::timeTag($channelRestriction->createdAt) }}</td></tr>
<tr><th scope="row">{{ __('admin.users.channel.until') }}</th><td>@if ($channelRestriction->expiresAt !== null){{ Format::timeTag($channelRestriction->expiresAt) }}@else{{ __('admin.users.channel.forever') }}@endif</td></tr>
<tr><th scope="row">{{ __('admin.common.reason') }}</th><td><bdi class="pre-wrap">{{ $channelRestriction->reason }}</bdi></td></tr>
</tbody>
</x-table>
@endif
