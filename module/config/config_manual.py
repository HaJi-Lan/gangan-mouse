# This Python file uses the following encoding: utf-8
# @author runhey
# github https://github.com/runhey

class ConfigManual:
    """
    module.device
    """

    SCHEDULER_PRIORITY = """
        Restart > KekkaiUtilize > KekkaiActivation > RealmRaid > RyouToppa > Exploration
        > Dokan > AbyssShadows > DemonRetreat
        > Orochi > Sougenbi > FallenSun > EternitySea > SixRealms > OtherWorldTwilight
        > ActivityShikigami
        > BondlingFairyland > EvoZone > GoryouRealm > HeroTest
        > Hyakkiyakou > MetaDemon > FrogBoss > MemoryScrolls
        """

    DEVICE_OVER_HTTP = False
    FORWARD_PORT_RANGE = (20000, 21000)
    REVERSE_SERVER_PORT = 7903

    # ASCREENCAP_FILEPATH_LOCAL = './bin/ascreencap'
    # ASCREENCAP_FILEPATH_REMOTE = '/data/local/tmp/ascreencap'

    # 'DroidCast', 'DroidCast_raw'
    DROIDCAST_VERSION = 'DroidCast'
    DROIDCAST_FILEPATH_LOCAL = './bin/droidcast/DroidCast_raw-release-1.0.apk'
    DROIDCAST_FILEPATH_REMOTE = '/data/local/tmp/DroidCast_raw.apk'

    MINITOUCH_FILEPATH_REMOTE = '/data/local/tmp/minitouch'
