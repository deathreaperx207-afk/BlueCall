/* A stand-in for the PipeWire device ("card") of a Bluetooth phone, used by
 * tests/pipewire_live.rs. No Bluetooth is involved.
 *
 * It exports a device that looks to clients like the card PipeWire's
 * Bluetooth plugin creates for a phone: `device.api = bluez5`, the phone's
 * address, and the profiles `off` and `audio-gateway`. Every `Profile` it is
 * asked to set is parsed the way the Bluetooth plugin parses it and written
 * to standard output as one line:
 *
 *     set-profile index=<n> save=<0|1>
 *
 * Usage: fake-bt-card AA:BB:CC:DD:EE:FF
 */
#include <errno.h>
#include <stdbool.h>
#include <stdio.h>

#include <spa/monitor/device.h>
#include <spa/monitor/utils.h>
#include <spa/param/param.h>
#include <spa/param/profile.h>
#include <spa/pod/builder.h>
#include <spa/pod/parser.h>
#include <spa/utils/result.h>

#include <pipewire/pipewire.h>

struct profile {
	uint32_t index;
	const char *name;
	const char *description;
	int32_t priority;
};

/* Names and indexes as in PipeWire's bluez5-device.c. */
static const struct profile profiles[] = {
	{ 0, "off", "Off", 0 },
	{ 1 << 16, "audio-gateway", "Audio Gateway (A2DP Source & HSP/HFP AG)", 256 },
};

#define IDX_EnumProfile	0
#define IDX_Profile	1

struct impl {
	struct spa_device device;
	struct spa_hook_list hooks;
	struct spa_device_info info;
	struct spa_param_info params[2];
	const char *address;
	uint32_t active;	/* position in `profiles` */
};

static void emit_info(struct impl *this, bool full)
{
	uint64_t old = full ? this->info.change_mask : 0;
	struct spa_dict_item items[] = {
		{ "device.api", "bluez5" },
		{ "media.class", "Audio/Device" },
		{ "api.bluez5.address", this->address },
	};

	if (full)
		this->info.change_mask = SPA_DEVICE_CHANGE_MASK_PROPS | SPA_DEVICE_CHANGE_MASK_PARAMS;
	if (this->info.change_mask) {
		this->info.props = &SPA_DICT_INIT_ARRAY(items);
		spa_device_emit_info(&this->hooks, &this->info);
		this->info.change_mask = old;
	}
}

static int impl_add_listener(void *object, struct spa_hook *listener,
		const struct spa_device_events *events, void *data)
{
	struct impl *this = object;
	struct spa_hook_list save;

	spa_hook_list_isolate(&this->hooks, &save, listener, events, data);
	emit_info(this, true);
	spa_hook_list_join(&this->hooks, &save);
	return 0;
}

static int impl_sync(void *object, int seq)
{
	struct impl *this = object;

	spa_device_emit_result(&this->hooks, seq, 0, 0, NULL);
	return 0;
}

static struct spa_pod *build_profile(struct spa_pod_builder *b, uint32_t id,
		const struct profile *profile, bool current)
{
	struct spa_pod_frame f[2];

	spa_pod_builder_push_object(b, &f[0], SPA_TYPE_OBJECT_ParamProfile, id);
	spa_pod_builder_add(b,
		SPA_PARAM_PROFILE_index, SPA_POD_Int(profile->index),
		SPA_PARAM_PROFILE_name, SPA_POD_String(profile->name),
		SPA_PARAM_PROFILE_description, SPA_POD_String(profile->description),
		SPA_PARAM_PROFILE_priority, SPA_POD_Int(profile->priority),
		SPA_PARAM_PROFILE_available, SPA_POD_Id(SPA_PARAM_AVAILABILITY_yes),
		0);
	if (profile->index != 0) {
		spa_pod_builder_prop(b, SPA_PARAM_PROFILE_classes, 0);
		spa_pod_builder_push_struct(b, &f[1]);
		spa_pod_builder_add_struct(b,
			SPA_POD_String("Audio/Source"),
			SPA_POD_Int(1));
		spa_pod_builder_pop(b, &f[1]);
	}
	if (current) {
		spa_pod_builder_prop(b, SPA_PARAM_PROFILE_save, 0);
		spa_pod_builder_bool(b, false);
	}
	return spa_pod_builder_pop(b, &f[0]);
}

static int impl_enum_params(void *object, int seq, uint32_t id, uint32_t start,
		uint32_t num, const struct spa_pod *filter)
{
	struct impl *this = object;
	struct spa_result_device_params result;
	struct spa_pod_builder b = { 0 };
	uint8_t buffer[1024];
	uint32_t count = 0;

	(void)filter;
	if (num == 0)
		return -EINVAL;

	result.id = id;
	result.next = start;
	for (;;) {
		result.index = result.next++;
		spa_pod_builder_init(&b, buffer, sizeof(buffer));
		switch (id) {
		case SPA_PARAM_EnumProfile:
			if (result.index >= SPA_N_ELEMENTS(profiles))
				return 0;
			result.param = build_profile(&b, id, &profiles[result.index], false);
			break;
		case SPA_PARAM_Profile:
			if (result.index > 0)
				return 0;
			result.param = build_profile(&b, id, &profiles[this->active], true);
			break;
		default:
			return -ENOENT;
		}
		spa_device_emit_result(&this->hooks, seq, 0,
				SPA_RESULT_TYPE_DEVICE_PARAMS, &result);
		if (++count == num)
			return 0;
	}
}

static int impl_set_param(void *object, uint32_t id, uint32_t flags,
		const struct spa_pod *param)
{
	struct impl *this = object;
	uint32_t index = 0, i;
	bool save = false;

	(void)flags;
	if (id != SPA_PARAM_Profile)
		return -ENOENT;
	if (param == NULL)
		return -EINVAL;

	/* The same call PipeWire's Bluetooth device uses for a new profile. */
	if (spa_pod_parse_object(param,
			SPA_TYPE_OBJECT_ParamProfile, NULL,
			SPA_PARAM_PROFILE_index, SPA_POD_Int(&index),
			SPA_PARAM_PROFILE_save, SPA_POD_OPT_Bool(&save)) < 0) {
		printf("set-profile unreadable\n");
		fflush(stdout);
		return -EINVAL;
	}
	for (i = 0; i < SPA_N_ELEMENTS(profiles); i++)
		if (profiles[i].index == index)
			break;
	if (i == SPA_N_ELEMENTS(profiles)) {
		printf("set-profile index=%u unknown\n", index);
		fflush(stdout);
		return -EINVAL;
	}
	printf("set-profile index=%u save=%d\n", index, save ? 1 : 0);
	fflush(stdout);

	if (this->active != i) {
		this->active = i;
		this->info.change_mask |= SPA_DEVICE_CHANGE_MASK_PARAMS;
		this->params[IDX_Profile].flags ^= SPA_PARAM_INFO_SERIAL;
		emit_info(this, false);
	}
	return 0;
}

static const struct spa_device_methods impl_device = {
	SPA_VERSION_DEVICE_METHODS,
	.add_listener = impl_add_listener,
	.sync = impl_sync,
	.enum_params = impl_enum_params,
	.set_param = impl_set_param,
};

static void on_core_error(void *data, uint32_t id, int seq, int res, const char *message)
{
	struct pw_main_loop *loop = data;

	(void)seq;
	fprintf(stderr, "fake-bt-card: error id:%u %s: %s\n", id, spa_strerror(res), message);
	if (id == PW_ID_CORE && res == -EPIPE)
		pw_main_loop_quit(loop);
}

static const struct pw_core_events core_events = {
	PW_VERSION_CORE_EVENTS,
	.error = on_core_error,
};

int main(int argc, char *argv[])
{
	struct impl impl = { 0 };
	struct pw_main_loop *loop;
	struct pw_context *context;
	struct pw_core *core;
	struct spa_hook core_listener;
	struct pw_properties *props;
	char name[64], *c;

	if (argc != 2) {
		fprintf(stderr, "usage: %s ADDRESS\n", argv[0]);
		return 2;
	}

	pw_init(&argc, &argv);
	loop = pw_main_loop_new(NULL);
	context = loop ? pw_context_new(pw_main_loop_get_loop(loop), NULL, 0) : NULL;
	core = context ? pw_context_connect(context, NULL, 0) : NULL;
	if (core == NULL) {
		fprintf(stderr, "fake-bt-card: cannot connect to PipeWire: %m\n");
		return 1;
	}
	pw_core_add_listener(core, &core_listener, &core_events, loop);

	impl.address = argv[1];
	impl.active = 1;	/* a connected phone's card is in `audio-gateway` */
	impl.device.iface = SPA_INTERFACE_INIT(SPA_TYPE_INTERFACE_Device,
			SPA_VERSION_DEVICE, &impl_device, &impl);
	spa_hook_list_init(&impl.hooks);
	impl.info = SPA_DEVICE_INFO_INIT();
	impl.params[IDX_EnumProfile] = SPA_PARAM_INFO(SPA_PARAM_EnumProfile, SPA_PARAM_INFO_READ);
	impl.params[IDX_Profile] = SPA_PARAM_INFO(SPA_PARAM_Profile, SPA_PARAM_INFO_READWRITE);
	impl.info.params = impl.params;
	impl.info.n_params = SPA_N_ELEMENTS(impl.params);

	/* `bluez_card.AA_BB_…`, the name WirePlumber gives such a card. */
	snprintf(name, sizeof(name), "bluez_card.%s", impl.address);
	for (c = name; *c; c++)
		if (*c == ':')
			*c = '_';
	props = pw_properties_new(
			"device.api", "bluez5",
			"device.name", name,
			"device.description", "Stand-in phone",
			"media.class", "Audio/Device",
			NULL);
	if (pw_core_export(core, SPA_TYPE_INTERFACE_Device, &props->dict, &impl.device, 0) == NULL) {
		fprintf(stderr, "fake-bt-card: cannot export the device: %m\n");
		return 1;
	}
	pw_properties_free(props);

	pw_main_loop_run(loop);

	pw_context_destroy(context);
	pw_main_loop_destroy(loop);
	pw_deinit();
	return 0;
}
