// JAZMIN browser reader: read-only, async, no dependencies (TASKS F-2). Runs in browsers (also from file://) and in
// Node 22+, using WebCrypto and DecompressionStream. Reads format 1.0 files: plain, key, password and
// access-controlled (owner and access keys, online keys with an unlock token), appended files, several tables and
// embedded files. Files are read in slices (a File or Blob is never loaded whole). Brotli sections cannot be read:
// browsers have no Brotli decompressor.
// A classic script (browsers block module scripts on file://): it defines globalThis.JazminBrowser.
// Built by js/scripts/build-browser.mjs from js/browser/src: change those, then run it.
(function (global) {
  'use strict';

  const PREAMBLE = 64;
  const TRAILER = 44;
  const ENVELOPE = 16;
  const FLAG_ENCRYPTED = 0x1;
  const FLAG_PASSWORD = 0x2;
  const FLAG_ACCESS = 0x4;
  const FLAG_APPENDED = 0x8; // appended to (spec 11.2): verify() checks that a file with appends says so
  const KNOWN_FLAGS = 0xf;
  const CODEC_NONE = 0;
  const CODEC_DEFLATE = 1;
  const CODEC_BROTLI = 2;
  const MIN_KDF_ITERATIONS = 1000;
  const MAX_KDF_ITERATIONS = 10000000;
  const TYPE_NAMES = ['', 'bool', 'int', 'float', 'decimal', 'string', 'datetime', 'binary', 'json', 'list', 'object'];
  const ENCODING = { plain: 0, delta: 1, dictionary: 2, bitmap: 3, scaled: 4, nested: 5 };
  const NESTED_COLUMNS = 'nested-columns'; // reader feature (spec 5.4): list and object columns
  const MAX_NESTING_DEPTH = 64;
  const isNested = (type) => type === 'list' || type === 'object';
  const HAS_NULLS = 0x10;
  const POW10 = Array.from({ length: 23 }, (_, s) => 10 ** s);
  const SLOT_ID = 8;
  const SLOT_ENTRY = SLOT_ID + 8;
  const PAGE_ENTRY = SLOT_ID + 8 + 4 + 32;
  const ONLINE_SLOT = 0x80000000;
  const WHOLE_TABLE = '*';
  const EVERYONE = '*';
  const subtle = global.crypto.subtle;
  const utf8 = new TextEncoder();
  const fromUtf8 = new TextDecoder('utf-8', { fatal: false });
  // Simple case folding for the `icontains` filter (spec 9.2): every code point folded to one by the CaseFolding.txt
  // mappings of status C or S, so this reader matches strings as the other libraries do. The table is generated.
  // >>> simple case-fold table (scripts/make-case-fold.mjs) — do not edit between the markers.
  const SIMPLE_FOLD = new Map([
    [65,97], [66,98], [67,99], [68,100], [69,101], [70,102], [71,103], [72,104], [73,105], [74,106], [75,107], [76,108],
    [77,109], [78,110], [79,111], [80,112], [81,113], [82,114], [83,115], [84,116], [85,117], [86,118], [87,119],
    [88,120], [89,121], [90,122], [181,956], [192,224], [193,225], [194,226], [195,227], [196,228], [197,229],
    [198,230], [199,231], [200,232], [201,233], [202,234], [203,235], [204,236], [205,237], [206,238], [207,239],
    [208,240], [209,241], [210,242], [211,243], [212,244], [213,245], [214,246], [216,248], [217,249], [218,250],
    [219,251], [220,252], [221,253], [222,254], [256,257], [258,259], [260,261], [262,263], [264,265], [266,267],
    [268,269], [270,271], [272,273], [274,275], [276,277], [278,279], [280,281], [282,283], [284,285], [286,287],
    [288,289], [290,291], [292,293], [294,295], [296,297], [298,299], [300,301], [302,303], [306,307], [308,309],
    [310,311], [313,314], [315,316], [317,318], [319,320], [321,322], [323,324], [325,326], [327,328], [330,331],
    [332,333], [334,335], [336,337], [338,339], [340,341], [342,343], [344,345], [346,347], [348,349], [350,351],
    [352,353], [354,355], [356,357], [358,359], [360,361], [362,363], [364,365], [366,367], [368,369], [370,371],
    [372,373], [374,375], [376,255], [377,378], [379,380], [381,382], [383,115], [385,595], [386,387], [388,389],
    [390,596], [391,392], [393,598], [394,599], [395,396], [398,477], [399,601], [400,603], [401,402], [403,608],
    [404,611], [406,617], [407,616], [408,409], [412,623], [413,626], [415,629], [416,417], [418,419], [420,421],
    [422,640], [423,424], [425,643], [428,429], [430,648], [431,432], [433,650], [434,651], [435,436], [437,438],
    [439,658], [440,441], [444,445], [452,454], [453,454], [455,457], [456,457], [458,460], [459,460], [461,462],
    [463,464], [465,466], [467,468], [469,470], [471,472], [473,474], [475,476], [478,479], [480,481], [482,483],
    [484,485], [486,487], [488,489], [490,491], [492,493], [494,495], [497,499], [498,499], [500,501], [502,405],
    [503,447], [504,505], [506,507], [508,509], [510,511], [512,513], [514,515], [516,517], [518,519], [520,521],
    [522,523], [524,525], [526,527], [528,529], [530,531], [532,533], [534,535], [536,537], [538,539], [540,541],
    [542,543], [544,414], [546,547], [548,549], [550,551], [552,553], [554,555], [556,557], [558,559], [560,561],
    [562,563], [570,11365], [571,572], [573,410], [574,11366], [577,578], [579,384], [580,649], [581,652], [582,583],
    [584,585], [586,587], [588,589], [590,591], [837,953], [880,881], [882,883], [886,887], [895,1011], [902,940],
    [904,941], [905,942], [906,943], [908,972], [910,973], [911,974], [913,945], [914,946], [915,947], [916,948],
    [917,949], [918,950], [919,951], [920,952], [921,953], [922,954], [923,955], [924,956], [925,957], [926,958],
    [927,959], [928,960], [929,961], [931,963], [932,964], [933,965], [934,966], [935,967], [936,968], [937,969],
    [938,970], [939,971], [962,963], [975,983], [976,946], [977,952], [981,966], [982,960], [984,985], [986,987],
    [988,989], [990,991], [992,993], [994,995], [996,997], [998,999], [1000,1001], [1002,1003], [1004,1005],
    [1006,1007], [1008,954], [1009,961], [1012,952], [1013,949], [1015,1016], [1017,1010], [1018,1019], [1021,891],
    [1022,892], [1023,893], [1024,1104], [1025,1105], [1026,1106], [1027,1107], [1028,1108], [1029,1109], [1030,1110],
    [1031,1111], [1032,1112], [1033,1113], [1034,1114], [1035,1115], [1036,1116], [1037,1117], [1038,1118], [1039,1119],
    [1040,1072], [1041,1073], [1042,1074], [1043,1075], [1044,1076], [1045,1077], [1046,1078], [1047,1079], [1048,1080],
    [1049,1081], [1050,1082], [1051,1083], [1052,1084], [1053,1085], [1054,1086], [1055,1087], [1056,1088], [1057,1089],
    [1058,1090], [1059,1091], [1060,1092], [1061,1093], [1062,1094], [1063,1095], [1064,1096], [1065,1097], [1066,1098],
    [1067,1099], [1068,1100], [1069,1101], [1070,1102], [1071,1103], [1120,1121], [1122,1123], [1124,1125], [1126,1127],
    [1128,1129], [1130,1131], [1132,1133], [1134,1135], [1136,1137], [1138,1139], [1140,1141], [1142,1143], [1144,1145],
    [1146,1147], [1148,1149], [1150,1151], [1152,1153], [1162,1163], [1164,1165], [1166,1167], [1168,1169], [1170,1171],
    [1172,1173], [1174,1175], [1176,1177], [1178,1179], [1180,1181], [1182,1183], [1184,1185], [1186,1187], [1188,1189],
    [1190,1191], [1192,1193], [1194,1195], [1196,1197], [1198,1199], [1200,1201], [1202,1203], [1204,1205], [1206,1207],
    [1208,1209], [1210,1211], [1212,1213], [1214,1215], [1216,1231], [1217,1218], [1219,1220], [1221,1222], [1223,1224],
    [1225,1226], [1227,1228], [1229,1230], [1232,1233], [1234,1235], [1236,1237], [1238,1239], [1240,1241], [1242,1243],
    [1244,1245], [1246,1247], [1248,1249], [1250,1251], [1252,1253], [1254,1255], [1256,1257], [1258,1259], [1260,1261],
    [1262,1263], [1264,1265], [1266,1267], [1268,1269], [1270,1271], [1272,1273], [1274,1275], [1276,1277], [1278,1279],
    [1280,1281], [1282,1283], [1284,1285], [1286,1287], [1288,1289], [1290,1291], [1292,1293], [1294,1295], [1296,1297],
    [1298,1299], [1300,1301], [1302,1303], [1304,1305], [1306,1307], [1308,1309], [1310,1311], [1312,1313], [1314,1315],
    [1316,1317], [1318,1319], [1320,1321], [1322,1323], [1324,1325], [1326,1327], [1329,1377], [1330,1378], [1331,1379],
    [1332,1380], [1333,1381], [1334,1382], [1335,1383], [1336,1384], [1337,1385], [1338,1386], [1339,1387], [1340,1388],
    [1341,1389], [1342,1390], [1343,1391], [1344,1392], [1345,1393], [1346,1394], [1347,1395], [1348,1396], [1349,1397],
    [1350,1398], [1351,1399], [1352,1400], [1353,1401], [1354,1402], [1355,1403], [1356,1404], [1357,1405], [1358,1406],
    [1359,1407], [1360,1408], [1361,1409], [1362,1410], [1363,1411], [1364,1412], [1365,1413], [1366,1414],
    [4256,11520], [4257,11521], [4258,11522], [4259,11523], [4260,11524], [4261,11525], [4262,11526], [4263,11527],
    [4264,11528], [4265,11529], [4266,11530], [4267,11531], [4268,11532], [4269,11533], [4270,11534], [4271,11535],
    [4272,11536], [4273,11537], [4274,11538], [4275,11539], [4276,11540], [4277,11541], [4278,11542], [4279,11543],
    [4280,11544], [4281,11545], [4282,11546], [4283,11547], [4284,11548], [4285,11549], [4286,11550], [4287,11551],
    [4288,11552], [4289,11553], [4290,11554], [4291,11555], [4292,11556], [4293,11557], [4295,11559], [4301,11565],
    [5112,5104], [5113,5105], [5114,5106], [5115,5107], [5116,5108], [5117,5109], [7296,1074], [7297,1076], [7298,1086],
    [7299,1089], [7300,1090], [7301,1090], [7302,1098], [7303,1123], [7304,42571], [7305,7306], [7312,4304],
    [7313,4305], [7314,4306], [7315,4307], [7316,4308], [7317,4309], [7318,4310], [7319,4311], [7320,4312], [7321,4313],
    [7322,4314], [7323,4315], [7324,4316], [7325,4317], [7326,4318], [7327,4319], [7328,4320], [7329,4321], [7330,4322],
    [7331,4323], [7332,4324], [7333,4325], [7334,4326], [7335,4327], [7336,4328], [7337,4329], [7338,4330], [7339,4331],
    [7340,4332], [7341,4333], [7342,4334], [7343,4335], [7344,4336], [7345,4337], [7346,4338], [7347,4339], [7348,4340],
    [7349,4341], [7350,4342], [7351,4343], [7352,4344], [7353,4345], [7354,4346], [7357,4349], [7358,4350], [7359,4351],
    [7680,7681], [7682,7683], [7684,7685], [7686,7687], [7688,7689], [7690,7691], [7692,7693], [7694,7695], [7696,7697],
    [7698,7699], [7700,7701], [7702,7703], [7704,7705], [7706,7707], [7708,7709], [7710,7711], [7712,7713], [7714,7715],
    [7716,7717], [7718,7719], [7720,7721], [7722,7723], [7724,7725], [7726,7727], [7728,7729], [7730,7731], [7732,7733],
    [7734,7735], [7736,7737], [7738,7739], [7740,7741], [7742,7743], [7744,7745], [7746,7747], [7748,7749], [7750,7751],
    [7752,7753], [7754,7755], [7756,7757], [7758,7759], [7760,7761], [7762,7763], [7764,7765], [7766,7767], [7768,7769],
    [7770,7771], [7772,7773], [7774,7775], [7776,7777], [7778,7779], [7780,7781], [7782,7783], [7784,7785], [7786,7787],
    [7788,7789], [7790,7791], [7792,7793], [7794,7795], [7796,7797], [7798,7799], [7800,7801], [7802,7803], [7804,7805],
    [7806,7807], [7808,7809], [7810,7811], [7812,7813], [7814,7815], [7816,7817], [7818,7819], [7820,7821], [7822,7823],
    [7824,7825], [7826,7827], [7828,7829], [7835,7777], [7838,223], [7840,7841], [7842,7843], [7844,7845], [7846,7847],
    [7848,7849], [7850,7851], [7852,7853], [7854,7855], [7856,7857], [7858,7859], [7860,7861], [7862,7863], [7864,7865],
    [7866,7867], [7868,7869], [7870,7871], [7872,7873], [7874,7875], [7876,7877], [7878,7879], [7880,7881], [7882,7883],
    [7884,7885], [7886,7887], [7888,7889], [7890,7891], [7892,7893], [7894,7895], [7896,7897], [7898,7899], [7900,7901],
    [7902,7903], [7904,7905], [7906,7907], [7908,7909], [7910,7911], [7912,7913], [7914,7915], [7916,7917], [7918,7919],
    [7920,7921], [7922,7923], [7924,7925], [7926,7927], [7928,7929], [7930,7931], [7932,7933], [7934,7935], [7944,7936],
    [7945,7937], [7946,7938], [7947,7939], [7948,7940], [7949,7941], [7950,7942], [7951,7943], [7960,7952], [7961,7953],
    [7962,7954], [7963,7955], [7964,7956], [7965,7957], [7976,7968], [7977,7969], [7978,7970], [7979,7971], [7980,7972],
    [7981,7973], [7982,7974], [7983,7975], [7992,7984], [7993,7985], [7994,7986], [7995,7987], [7996,7988], [7997,7989],
    [7998,7990], [7999,7991], [8008,8000], [8009,8001], [8010,8002], [8011,8003], [8012,8004], [8013,8005], [8025,8017],
    [8027,8019], [8029,8021], [8031,8023], [8040,8032], [8041,8033], [8042,8034], [8043,8035], [8044,8036], [8045,8037],
    [8046,8038], [8047,8039], [8072,8064], [8073,8065], [8074,8066], [8075,8067], [8076,8068], [8077,8069], [8078,8070],
    [8079,8071], [8088,8080], [8089,8081], [8090,8082], [8091,8083], [8092,8084], [8093,8085], [8094,8086], [8095,8087],
    [8104,8096], [8105,8097], [8106,8098], [8107,8099], [8108,8100], [8109,8101], [8110,8102], [8111,8103], [8120,8112],
    [8121,8113], [8122,8048], [8123,8049], [8124,8115], [8126,953], [8136,8050], [8137,8051], [8138,8052], [8139,8053],
    [8140,8131], [8147,912], [8152,8144], [8153,8145], [8154,8054], [8155,8055], [8163,944], [8168,8160], [8169,8161],
    [8170,8058], [8171,8059], [8172,8165], [8184,8056], [8185,8057], [8186,8060], [8187,8061], [8188,8179], [8486,969],
    [8490,107], [8491,229], [8498,8526], [8544,8560], [8545,8561], [8546,8562], [8547,8563], [8548,8564], [8549,8565],
    [8550,8566], [8551,8567], [8552,8568], [8553,8569], [8554,8570], [8555,8571], [8556,8572], [8557,8573], [8558,8574],
    [8559,8575], [8579,8580], [9398,9424], [9399,9425], [9400,9426], [9401,9427], [9402,9428], [9403,9429], [9404,9430],
    [9405,9431], [9406,9432], [9407,9433], [9408,9434], [9409,9435], [9410,9436], [9411,9437], [9412,9438], [9413,9439],
    [9414,9440], [9415,9441], [9416,9442], [9417,9443], [9418,9444], [9419,9445], [9420,9446], [9421,9447], [9422,9448],
    [9423,9449], [11264,11312], [11265,11313], [11266,11314], [11267,11315], [11268,11316], [11269,11317],
    [11270,11318], [11271,11319], [11272,11320], [11273,11321], [11274,11322], [11275,11323], [11276,11324],
    [11277,11325], [11278,11326], [11279,11327], [11280,11328], [11281,11329], [11282,11330], [11283,11331],
    [11284,11332], [11285,11333], [11286,11334], [11287,11335], [11288,11336], [11289,11337], [11290,11338],
    [11291,11339], [11292,11340], [11293,11341], [11294,11342], [11295,11343], [11296,11344], [11297,11345],
    [11298,11346], [11299,11347], [11300,11348], [11301,11349], [11302,11350], [11303,11351], [11304,11352],
    [11305,11353], [11306,11354], [11307,11355], [11308,11356], [11309,11357], [11310,11358], [11311,11359],
    [11360,11361], [11362,619], [11363,7549], [11364,637], [11367,11368], [11369,11370], [11371,11372], [11373,593],
    [11374,625], [11375,592], [11376,594], [11378,11379], [11381,11382], [11390,575], [11391,576], [11392,11393],
    [11394,11395], [11396,11397], [11398,11399], [11400,11401], [11402,11403], [11404,11405], [11406,11407],
    [11408,11409], [11410,11411], [11412,11413], [11414,11415], [11416,11417], [11418,11419], [11420,11421],
    [11422,11423], [11424,11425], [11426,11427], [11428,11429], [11430,11431], [11432,11433], [11434,11435],
    [11436,11437], [11438,11439], [11440,11441], [11442,11443], [11444,11445], [11446,11447], [11448,11449],
    [11450,11451], [11452,11453], [11454,11455], [11456,11457], [11458,11459], [11460,11461], [11462,11463],
    [11464,11465], [11466,11467], [11468,11469], [11470,11471], [11472,11473], [11474,11475], [11476,11477],
    [11478,11479], [11480,11481], [11482,11483], [11484,11485], [11486,11487], [11488,11489], [11490,11491],
    [11499,11500], [11501,11502], [11506,11507], [42560,42561], [42562,42563], [42564,42565], [42566,42567],
    [42568,42569], [42570,42571], [42572,42573], [42574,42575], [42576,42577], [42578,42579], [42580,42581],
    [42582,42583], [42584,42585], [42586,42587], [42588,42589], [42590,42591], [42592,42593], [42594,42595],
    [42596,42597], [42598,42599], [42600,42601], [42602,42603], [42604,42605], [42624,42625], [42626,42627],
    [42628,42629], [42630,42631], [42632,42633], [42634,42635], [42636,42637], [42638,42639], [42640,42641],
    [42642,42643], [42644,42645], [42646,42647], [42648,42649], [42650,42651], [42786,42787], [42788,42789],
    [42790,42791], [42792,42793], [42794,42795], [42796,42797], [42798,42799], [42802,42803], [42804,42805],
    [42806,42807], [42808,42809], [42810,42811], [42812,42813], [42814,42815], [42816,42817], [42818,42819],
    [42820,42821], [42822,42823], [42824,42825], [42826,42827], [42828,42829], [42830,42831], [42832,42833],
    [42834,42835], [42836,42837], [42838,42839], [42840,42841], [42842,42843], [42844,42845], [42846,42847],
    [42848,42849], [42850,42851], [42852,42853], [42854,42855], [42856,42857], [42858,42859], [42860,42861],
    [42862,42863], [42873,42874], [42875,42876], [42877,7545], [42878,42879], [42880,42881], [42882,42883],
    [42884,42885], [42886,42887], [42891,42892], [42893,613], [42896,42897], [42898,42899], [42902,42903],
    [42904,42905], [42906,42907], [42908,42909], [42910,42911], [42912,42913], [42914,42915], [42916,42917],
    [42918,42919], [42920,42921], [42922,614], [42923,604], [42924,609], [42925,620], [42926,618], [42928,670],
    [42929,647], [42930,669], [42931,43859], [42932,42933], [42934,42935], [42936,42937], [42938,42939], [42940,42941],
    [42942,42943], [42944,42945], [42946,42947], [42948,42900], [42949,642], [42950,7566], [42951,42952], [42953,42954],
    [42955,612], [42956,42957], [42958,42959], [42960,42961], [42962,42963], [42964,42965], [42966,42967],
    [42968,42969], [42970,42971], [42972,411], [42973,631], [42978,636], [42997,42998], [43884,43851], [43885,43852],
    [43888,5024], [43889,5025], [43890,5026], [43891,5027], [43892,5028], [43893,5029], [43894,5030], [43895,5031],
    [43896,5032], [43897,5033], [43898,5034], [43899,5035], [43900,5036], [43901,5037], [43902,5038], [43903,5039],
    [43904,5040], [43905,5041], [43906,5042], [43907,5043], [43908,5044], [43909,5045], [43910,5046], [43911,5047],
    [43912,5048], [43913,5049], [43914,5050], [43915,5051], [43916,5052], [43917,5053], [43918,5054], [43919,5055],
    [43920,5056], [43921,5057], [43922,5058], [43923,5059], [43924,5060], [43925,5061], [43926,5062], [43927,5063],
    [43928,5064], [43929,5065], [43930,5066], [43931,5067], [43932,5068], [43933,5069], [43934,5070], [43935,5071],
    [43936,5072], [43937,5073], [43938,5074], [43939,5075], [43940,5076], [43941,5077], [43942,5078], [43943,5079],
    [43944,5080], [43945,5081], [43946,5082], [43947,5083], [43948,5084], [43949,5085], [43950,5086], [43951,5087],
    [43952,5088], [43953,5089], [43954,5090], [43955,5091], [43956,5092], [43957,5093], [43958,5094], [43959,5095],
    [43960,5096], [43961,5097], [43962,5098], [43963,5099], [43964,5100], [43965,5101], [43966,5102], [43967,5103],
    [64261,64262], [65313,65345], [65314,65346], [65315,65347], [65316,65348], [65317,65349], [65318,65350],
    [65319,65351], [65320,65352], [65321,65353], [65322,65354], [65323,65355], [65324,65356], [65325,65357],
    [65326,65358], [65327,65359], [65328,65360], [65329,65361], [65330,65362], [65331,65363], [65332,65364],
    [65333,65365], [65334,65366], [65335,65367], [65336,65368], [65337,65369], [65338,65370], [66560,66600],
    [66561,66601], [66562,66602], [66563,66603], [66564,66604], [66565,66605], [66566,66606], [66567,66607],
    [66568,66608], [66569,66609], [66570,66610], [66571,66611], [66572,66612], [66573,66613], [66574,66614],
    [66575,66615], [66576,66616], [66577,66617], [66578,66618], [66579,66619], [66580,66620], [66581,66621],
    [66582,66622], [66583,66623], [66584,66624], [66585,66625], [66586,66626], [66587,66627], [66588,66628],
    [66589,66629], [66590,66630], [66591,66631], [66592,66632], [66593,66633], [66594,66634], [66595,66635],
    [66596,66636], [66597,66637], [66598,66638], [66599,66639], [66736,66776], [66737,66777], [66738,66778],
    [66739,66779], [66740,66780], [66741,66781], [66742,66782], [66743,66783], [66744,66784], [66745,66785],
    [66746,66786], [66747,66787], [66748,66788], [66749,66789], [66750,66790], [66751,66791], [66752,66792],
    [66753,66793], [66754,66794], [66755,66795], [66756,66796], [66757,66797], [66758,66798], [66759,66799],
    [66760,66800], [66761,66801], [66762,66802], [66763,66803], [66764,66804], [66765,66805], [66766,66806],
    [66767,66807], [66768,66808], [66769,66809], [66770,66810], [66771,66811], [66928,66967], [66929,66968],
    [66930,66969], [66931,66970], [66932,66971], [66933,66972], [66934,66973], [66935,66974], [66936,66975],
    [66937,66976], [66938,66977], [66940,66979], [66941,66980], [66942,66981], [66943,66982], [66944,66983],
    [66945,66984], [66946,66985], [66947,66986], [66948,66987], [66949,66988], [66950,66989], [66951,66990],
    [66952,66991], [66953,66992], [66954,66993], [66956,66995], [66957,66996], [66958,66997], [66959,66998],
    [66960,66999], [66961,67000], [66962,67001], [66964,67003], [66965,67004], [68736,68800], [68737,68801],
    [68738,68802], [68739,68803], [68740,68804], [68741,68805], [68742,68806], [68743,68807], [68744,68808],
    [68745,68809], [68746,68810], [68747,68811], [68748,68812], [68749,68813], [68750,68814], [68751,68815],
    [68752,68816], [68753,68817], [68754,68818], [68755,68819], [68756,68820], [68757,68821], [68758,68822],
    [68759,68823], [68760,68824], [68761,68825], [68762,68826], [68763,68827], [68764,68828], [68765,68829],
    [68766,68830], [68767,68831], [68768,68832], [68769,68833], [68770,68834], [68771,68835], [68772,68836],
    [68773,68837], [68774,68838], [68775,68839], [68776,68840], [68777,68841], [68778,68842], [68779,68843],
    [68780,68844], [68781,68845], [68782,68846], [68783,68847], [68784,68848], [68785,68849], [68786,68850],
    [68944,68976], [68945,68977], [68946,68978], [68947,68979], [68948,68980], [68949,68981], [68950,68982],
    [68951,68983], [68952,68984], [68953,68985], [68954,68986], [68955,68987], [68956,68988], [68957,68989],
    [68958,68990], [68959,68991], [68960,68992], [68961,68993], [68962,68994], [68963,68995], [68964,68996],
    [68965,68997], [71840,71872], [71841,71873], [71842,71874], [71843,71875], [71844,71876], [71845,71877],
    [71846,71878], [71847,71879], [71848,71880], [71849,71881], [71850,71882], [71851,71883], [71852,71884],
    [71853,71885], [71854,71886], [71855,71887], [71856,71888], [71857,71889], [71858,71890], [71859,71891],
    [71860,71892], [71861,71893], [71862,71894], [71863,71895], [71864,71896], [71865,71897], [71866,71898],
    [71867,71899], [71868,71900], [71869,71901], [71870,71902], [71871,71903], [93760,93792], [93761,93793],
    [93762,93794], [93763,93795], [93764,93796], [93765,93797], [93766,93798], [93767,93799], [93768,93800],
    [93769,93801], [93770,93802], [93771,93803], [93772,93804], [93773,93805], [93774,93806], [93775,93807],
    [93776,93808], [93777,93809], [93778,93810], [93779,93811], [93780,93812], [93781,93813], [93782,93814],
    [93783,93815], [93784,93816], [93785,93817], [93786,93818], [93787,93819], [93788,93820], [93789,93821],
    [93790,93822], [93791,93823], [93856,93883], [93857,93884], [93858,93885], [93859,93886], [93860,93887],
    [93861,93888], [93862,93889], [93863,93890], [93864,93891], [93865,93892], [93866,93893], [93867,93894],
    [93868,93895], [93869,93896], [93870,93897], [93871,93898], [93872,93899], [93873,93900], [93874,93901],
    [93875,93902], [93876,93903], [93877,93904], [93878,93905], [93879,93906], [93880,93907], [122688,122689],
    [122696,122697], [122698,122699], [122701,122702], [122705,122706], [122728,122729], [122730,122731],
    [122732,122733], [122734,122735], [122738,122739], [122740,122741], [122742,122743], [122744,122745],
    [122746,122747], [122748,122749], [122750,122751], [122773,223], [125184,125218], [125185,125219], [125186,125220],
    [125187,125221], [125188,125222], [125189,125223], [125190,125224], [125191,125225], [125192,125226],
    [125193,125227], [125194,125228], [125195,125229], [125196,125230], [125197,125231], [125198,125232],
    [125199,125233], [125200,125234], [125201,125235], [125202,125236], [125203,125237], [125204,125238],
    [125205,125239], [125206,125240], [125207,125241], [125208,125242], [125209,125243], [125210,125244],
    [125211,125245], [125212,125246], [125213,125247], [125214,125248], [125215,125249], [125216,125250],
    [125217,125251],
  ]);
  // <<< simple case-fold table
  const foldCase = (s) => {
    let out = '';
    for (const ch of s) {
      const folded = SIMPLE_FOLD.get(ch.codePointAt(0));
      out += folded === undefined ? ch : String.fromCodePoint(folded);
    }
    return out;
  };

  class JazminError extends Error {
    constructor(message) {
      super(message);
      this.name = 'JazminError';
    }
  }

  class JazminFormatError extends JazminError {
    constructor(message) {
      super(message);
      this.name = 'JazminFormatError';
    }
  }

  class JazminKeyError extends JazminError {
    constructor(message) {
      super(message);
      this.name = 'JazminKeyError';
    }
  }

  /** An online key needs an unlock token from the owner's key service: send fileId and keyId to it. */
  class JazminUnlockRequiredError extends JazminKeyError {
    constructor(message, fileId, keyId) {
      super(message);
      this.name = 'JazminUnlockRequiredError';
      this.fileId = fileId;
      this.keyId = keyId;
    }
  }

  /** A stored file is locked (spec 6.8.1): reader.unlock(lock, { password, unlockToken }) opens it. */
  class JazminFileLockedError extends JazminKeyError {
    constructor(message, path, lock, kind) {
      super(message);
      this.name = 'JazminFileLockedError';
      this.path = path;
      this.lock = lock;
      this.kind = kind;
    }
  }

  /**
   * A File is a snapshot: once the file changes on disk (rewritten, appended to, replaced), the browser refuses to read
   * it. Choosing the file again gives a File that reads. `cause`: the browser's own error.
   */
  class JazminFileChangedError extends JazminError {
    constructor(cause) {
      super('The file changed on disk since it was opened: open it again.');
      this.name = 'JazminFileChangedError';
      this.cause = cause;
    }
  }

  // ---- bytes -------------------------------------------------------------------------------------

  const CRC_TABLE = (() => {
    const t = new Uint32Array(256);
    for (let n = 0; n < 256; n++) {
      let c = n;
      for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
      t[n] = c >>> 0;
    }
    return t;
  })();

  function crc32(bytes) {
    let crc = 0xffffffff;
    for (let i = 0; i < bytes.length; i++) crc = CRC_TABLE[(crc ^ bytes[i]) & 0xff] ^ (crc >>> 8);
    return (crc ^ 0xffffffff) >>> 0;
  }

  function hexToBytes(hex) {
    const out = new Uint8Array(hex.length / 2);
    for (let i = 0; i < out.length; i++) out[i] = parseInt(hex.substr(i * 2, 2), 16);
    return out;
  }

  const toHex = (bytes) => Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');

  const concat = (...parts) => {
    const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const p of parts) {
      out.set(p, at);
      at += p.length;
    }
    return out;
  };

  const equal = (a, b) => a.length === b.length && a.every((v, i) => v === b[i]);

  function compareBytes(a, b) {
    const n = Math.min(a.length, b.length);
    for (let i = 0; i < n; i++) if (a[i] !== b[i]) return a[i] - b[i];
    return a.length - b.length;
  }

  function base64ToBytes(text) {
    const bin = global.atob(text.replace(/\s+/g, ''));
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }

  const base64UrlToBytes = (text) => base64ToBytes(text.replace(/-/g, '+').replace(/_/g, '/') + '==='.slice((text.length + 3) % 4));

  function bytesToBase64Url(bytes) {
    let bin = '';
    for (const b of bytes) bin += String.fromCharCode(b);
    return global.btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  }

  const view = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);

  // A section is a read and several WebCrypto calls, each answered on another thread: sections read together overlap
  // those waits, which a key spanning thousands of partitions otherwise pays one after another (issue #258).
  const PARALLEL_SECTIONS = 16;
  const MERGE_GAP = 16 * 1024; // sections read together when this close (readSections)
  const MERGE_SPAN = 1024 * 1024; // and up to this many bytes at a time
  const MERGE_ITEMS = 256; // sections read and decoded at a time (inBatches)
  const STATS_LOADED = Promise.resolve();

  /**
   * Items in consecutive batches of at most MERGE_ITEMS whose sections (refOf(item)) add up to at most MERGE_SPAN bytes:
   * what is read and decoded at once.
   */
  function inBatches(items, refOf) {
    const batches = [];
    let bytes = Infinity;
    for (const item of items) {
      const length = refOf(item)?.length ?? 0;
      if (bytes + length > MERGE_SPAN || batches.at(-1).length >= MERGE_ITEMS) {
        batches.push([]);
        bytes = 0;
      }
      batches.at(-1).push(item);
      bytes += length;
    }
    return batches;
  }

  /** run(fn): calls fn() when fewer than `limit` calls are still running; a promise of its result. */
  function limiter(limit) {
    let active = 0;
    const waiting = [];
    let first = 0;
    const next = () => {
      while (active < limit && first < waiting.length) {
        active++;
        const start = waiting[first];
        waiting[first++] = null;
        start();
      }
      if (first === waiting.length) waiting.length = first = 0;
    };
    return (fn) => new Promise((resolve, reject) => {
      waiting.push(() => Promise.resolve().then(fn).then(resolve, reject).finally(() => {
        active--;
        next();
      }));
      next();
    });
  }

  // ---- cryptography (WebCrypto only) ---------------------------------------------------------------

  async function sha256(...parts) {
    return new Uint8Array(await subtle.digest('SHA-256', parts.length === 1 ? parts[0] : concat(...parts)));
  }

  const SHA256_K = new Int32Array([
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01,
    0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc,
    0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147,
    0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08,
    0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
  ]);

  /** SHA-256 (FIPS 180-4) fed in pieces, { update(bytes), digest() }: WebCrypto hashes only whole buffers. */
  function sha256Stream() {
    const h = new Int32Array([0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]);
    const w = new Int32Array(64);
    const block = new Uint8Array(64);
    const blockView = view(block);
    let filled = 0;
    let total = 0;
    const compress = (dv, at) => {
      for (let i = 0; i < 16; i++) w[i] = dv.getInt32(at + 4 * i, false);
      for (let i = 16; i < 64; i++) {
        const x = w[i - 15];
        const y = w[i - 2];
        w[i] = (w[i - 16] + (((x >>> 7) | (x << 25)) ^ ((x >>> 18) | (x << 14)) ^ (x >>> 3)) + w[i - 7]
          + (((y >>> 17) | (y << 15)) ^ ((y >>> 19) | (y << 13)) ^ (y >>> 10))) | 0;
      }
      let a = h[0];
      let b2 = h[1];
      let c = h[2];
      let d = h[3];
      let e = h[4];
      let f = h[5];
      let g = h[6];
      let hh = h[7];
      for (let i = 0; i < 64; i++) {
        const t1 = (hh + (((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7))) + ((e & f) ^ (~e & g)) + SHA256_K[i] + w[i]) | 0;
        const t2 = ((((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10))) + ((a & b2) ^ (a & c) ^ (b2 & c))) | 0;
        hh = g;
        g = f;
        f = e;
        e = (d + t1) | 0;
        d = c;
        c = b2;
        b2 = a;
        a = (t1 + t2) | 0;
      }
      h[0] = (h[0] + a) | 0;
      h[1] = (h[1] + b2) | 0;
      h[2] = (h[2] + c) | 0;
      h[3] = (h[3] + d) | 0;
      h[4] = (h[4] + e) | 0;
      h[5] = (h[5] + f) | 0;
      h[6] = (h[6] + g) | 0;
      h[7] = (h[7] + hh) | 0;
    };
    return {
      update(bytes) {
        total += bytes.length;
        let i = 0;
        if (filled) {
          const n = Math.min(64 - filled, bytes.length);
          block.set(bytes.subarray(0, n), filled);
          filled += n;
          i = n;
          if (filled < 64) return;
          compress(blockView, 0);
          filled = 0;
        }
        const dv = view(bytes);
        for (; i + 64 <= bytes.length; i += 64) compress(dv, i);
        if (i < bytes.length) {
          block.set(bytes.subarray(i), 0);
          filled = bytes.length - i;
        }
      },
      digest() {
        block[filled++] = 0x80;
        if (filled > 56) {
          block.fill(0, filled);
          compress(blockView, 0);
          filled = 0;
        }
        block.fill(0, filled, 56);
        blockView.setUint32(56, Math.floor(total / 0x20000000), false);
        blockView.setUint32(60, (total * 8) >>> 0, false);
        compress(blockView, 0);
        const out = new Uint8Array(32);
        const v = view(out);
        for (let i = 0; i < 8; i++) v.setUint32(4 * i, h[i], false);
        return out;
      },
    };
  }

  async function hkdf(ikm, salt, info, bits = 256) {
    const base = await subtle.importKey('raw', ikm, 'HKDF', false, ['deriveBits']);
    return new Uint8Array(await subtle.deriveBits({ name: 'HKDF', hash: 'SHA-256', salt, info: utf8.encode(info) }, base, bits));
  }

  async function hmacSha256(key, data) {
    const k = await subtle.importKey('raw', key, { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
    return new Uint8Array(await subtle.sign('HMAC', k, data));
  }

  async function pbkdf2(password, salt, iterations) {
    const base = await subtle.importKey('raw', utf8.encode(password), 'PBKDF2', false, ['deriveBits']);
    return new Uint8Array(await subtle.deriveBits({ name: 'PBKDF2', hash: 'SHA-256', salt, iterations }, base, 256));
  }

  async function decrypt(keyBytes, payload, aad) {
    if (payload.length < 28) throw new JazminKeyError('Encrypted section is too short');
    const key = await subtle.importKey('raw', keyBytes, 'AES-GCM', false, ['decrypt']);
    try {
      return new Uint8Array(await subtle.decrypt({ name: 'AES-GCM', iv: payload.subarray(0, 12), additionalData: aad }, key, payload.subarray(12)));
    } catch {
      throw new JazminKeyError('Decryption failed - wrong key or password, or the file was tampered with');
    }
  }

  async function inflateRaw(bytes, rawLength) {
    // Written into the stream as they are: a Blob made of them would be another trip to the browser's blob store.
    const inflate = new DecompressionStream('deflate-raw');
    const input = inflate.writable.getWriter();
    input.write(bytes).catch(() => {}); // a failure is the reader's to report
    input.close().catch(() => {});
    const reader = inflate.readable.getReader();
    const out = new Uint8Array(rawLength);
    let at = 0;
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        if (at + value.length > rawLength) throw new JazminFormatError('A section is longer than its declared length'); // stops a decompression bomb
        out.set(value, at);
        at += value.length;
      }
    } catch (error) {
      if (error instanceof JazminError) throw error;
      throw new JazminFormatError('A section could not be decompressed');
    } finally {
      reader.cancel().catch(() => {});
    }
    if (at !== rawLength) throw new JazminFormatError('A section has the wrong decompressed length');
    return out;
  }

  /**
   * Whether `publicKey` (from the file's signature section) belongs to this owner key. The signing key is derived as in
   * spec 7.6.1: d = (HKDF(owner key, "", "JAZMIN/1/owner-signing", 48) mod (n - 1)) + 1. WebCrypto cannot compute d's
   * public point in every browser, so d is imported with the file's point and a challenge is signed: the signature
   * verifies against that point only when the point is d's.
   */
  async function verifySignature(publicKey, message, signature) {
    let key;
    try {
      key = await subtle.importKey('raw', publicKey, { name: 'ECDSA', namedCurve: 'P-256' }, false, ['verify']);
    } catch {
      return false; // not a point on the curve: a signature that doesn't verify
    }
    return subtle.verify({ name: 'ECDSA', hash: 'SHA-256' }, key, signature, message);
  }

  // ---- keys ---------------------------------------------------------------------------------------

  // A master (owner) key controls the whole of a shared file: in a page it could be stolen, so browsers never take one.
  const MASTER_KEY_REFUSED = "A master key can't be used in a browser for a shared file: it controls the whole file, and a page could leak it. "
    + "Open the file with an access key. To see everything, the owner can create a full-read access key "
    + "(grantAccess(file, ownerKey, key, { rows: '*', columns: '*' }) in the library).";

  async function checksum(bytes) {
    return (await sha256(bytes)).subarray(0, 4);
  }

  /** A key's text: { kind: 'owner', bytes } (jzk1-) or { kind: 'access', secret, fingerprint } (jza1-); checksums are verified. */
  async function parseKey(text) {
    const t = typeof text === 'string' ? text.trim() : '';
    if (t.startsWith('jzk1-')) {
      const raw = base64UrlToBytes(t.slice(5));
      if (raw.length !== 36) throw new JazminKeyError('Key text has the wrong length');
      if (!equal(await checksum(raw.subarray(0, 32)), raw.subarray(32))) throw new JazminKeyError('Key checksum mismatch - the key is mistyped or incomplete');
      return { kind: 'owner', bytes: raw.slice(0, 32) };
    }
    if (t.startsWith('jza1-')) {
      const raw = base64UrlToBytes(t.slice(5));
      if (raw.length !== 44) throw new JazminKeyError('Access key text has the wrong length');
      if (!equal(await checksum(raw.subarray(0, 40)), raw.subarray(40))) throw new JazminKeyError('Key checksum mismatch - the key is mistyped or incomplete');
      return { kind: 'access', secret: raw.slice(0, 32), fingerprint: raw.slice(32, 40) };
    }
    throw new JazminKeyError("A key starts with 'jzk1-' (master or owner key) or 'jza1-' (access key)");
  }

  /** Key text ("jzk1-...") of 32 key bytes. */
  async function keyText(bytes) {
    return `jzk1-${bytesToBase64Url(concat(bytes, await checksum(bytes)))}`;
  }

  async function parseUnlockToken(text) {
    const t = typeof text === 'string' ? text.trim() : '';
    if (!t.startsWith('jzu1-')) throw new JazminKeyError("An unlock token starts with 'jzu1-'");
    const raw = base64UrlToBytes(t.slice(5));
    if (raw.length !== 36 || !equal(await checksum(raw.subarray(0, 32)), raw.subarray(32))) {
      throw new JazminKeyError('Unlock token checksum mismatch - the token is mistyped or corrupted');
    }
    return raw.slice(0, 32);
  }

  const slotId = async (secret) => (await sha256(utf8.encode('JAZMIN/1/slot-id'), secret)).subarray(0, SLOT_ID);

  // ---- locked stored files (spec 6.8.1) ------------------------------------------------------------

  const LOCK_KINDS = ['password', 'online', 'both'];

  /** An online lock's secret from its unlock token: "jzf1-" + base64url(S || SHA-256(S)[0..3]). */
  async function parseFileUnlockToken(text) {
    const t = typeof text === 'string' ? text.trim() : '';
    if (!t.startsWith('jzf1-')) throw new JazminKeyError("A file unlock token starts with 'jzf1-'");
    const raw = base64UrlToBytes(t.slice(5));
    if (raw.length !== 36) throw new JazminKeyError('Unlock token has the wrong length');
    if (!equal(await checksum(raw.subarray(0, 32)), raw.subarray(32))) throw new JazminKeyError('Unlock token checksum mismatch - the token is mistyped or corrupted');
    return raw.slice(0, 32);
  }

  /** What a lock needs to open, in words. */
  function lockNeeds(kind) {
    const token = "an unlock token from the file owner's key service";
    return kind === 'password' ? 'its password' : kind === 'online' ? token : `its password and ${token}`;
  }

  /** The lock key L from its password and/or secret S. */
  async function lockKey(lock, password, secret) {
    const fromPassword = lock.kind === 'online' ? null : await pbkdf2(password, lock.salt, lock.iterations);
    if (lock.kind === 'password') return fromPassword;
    return hkdf(lock.kind === 'online' ? secret : concat(fromPassword, secret), lock.salt, `JAZMIN/1/lock/${lock.id}`);
  }

  const sealAad = (id, contentId) => utf8.encode(`JAZMIN/1/lock/${id}/${contentId}`);
  const groupAad = (id, group) => utf8.encode(`JAZMIN/1/lock/${id}/column-group/${group}`);

  /**
   * A key slot's masked columns (spec 7.6.8): { locks: Map(id -> lock), groups: Map(group -> { lock, sealed, column }) };
   * empty when the slot has none. A member that isn't well-formed is refused.
   */
  function readBundleMasks(masks) {
    const out = { locks: new Map(), groups: new Map() };
    if (masks === undefined) return out;
    const ok = (test) => {
      if (!test) throw new JazminFormatError("The key slot's masked columns are malformed");
    };
    ok(masks && typeof masks === 'object' && masks.locks && typeof masks.locks === 'object' && masks.groups && typeof masks.groups === 'object');
    for (const [id, l] of Object.entries(masks.locks)) {
      ok(l && LOCK_KINDS.includes(l.kind) && typeof l.salt === 'string');
      out.locks.set(id, { id, kind: l.kind, salt: base64ToBytes(l.salt), iterations: l.iterations, keys: new Map(), keyService: keyServiceAddress(l.keyService) });
    }
    for (const [group, g] of Object.entries(masks.groups)) {
      const c = g?.column;
      ok(g && out.locks.has(g.lock) && typeof g.sealed === 'string' && c && Number.isSafeInteger(c.table) && Number.isSafeInteger(c.position)
        && typeof c.name === 'string' && typeof c.type === 'string');
      out.groups.set(group, { lock: g.lock, sealed: g.sealed, column: c });
    }
    return out;
  }

  /** A key service's address (spec 6.8.2): an https URL without a user name, password or fragment; else undefined. */
  function keyServiceAddress(value) {
    if (typeof value !== 'string') return undefined;
    let url;
    try {
      url = new URL(value);
    } catch {
      return undefined;
    }
    const loopback = url.hostname === 'localhost' || url.hostname === '127.0.0.1' || url.hostname === '[::1]';
    return (url.protocol === 'https:' || (url.protocol === 'http:' && loopback)) && !url.username && !url.password && !url.hash ? url.href : undefined;
  }

  // ---- binary readers -----------------------------------------------------------------------------

  /** Little-endian reader over a Uint8Array, mirroring the library's ByteReader. */
  class Reader {
    constructor(bytes, pos = 0) {
      this.buf = bytes;
      this.view = view(bytes);
      this.pos = pos;
    }

    need(n) {
      if (!(n >= 0) || this.pos + n > this.buf.length) throw new JazminFormatError('Unexpected end of data');
    }

    get remaining() {
      return this.buf.length - this.pos;
    }

    byte() {
      this.need(1);
      return this.buf[this.pos++];
    }

    bytes(n) {
      this.need(n);
      const out = this.buf.subarray(this.pos, this.pos + n);
      this.pos += n;
      return out;
    }

    u16() {
      this.need(2);
      const v = this.view.getUint16(this.pos, true);
      this.pos += 2;
      return v;
    }

    float64() {
      this.need(8);
      const v = this.view.getFloat64(this.pos, true);
      this.pos += 8;
      return v;
    }

    /** Unsigned varint as a BigInt (up to `max` bytes). */
    bigVarUint(max = 10) {
      let result = 0n;
      let shift = 0n;
      for (let count = 0; ; count++) {
        if (count === max) throw new JazminFormatError('Varint too long');
        const b = this.byte();
        result |= BigInt(b & 0x7f) << shift;
        shift += 7n;
        if (!(b & 0x80)) return result;
      }
    }

    /**
     * Unsigned varint: read with numbers when it has at most 7 bytes (49 bits, exact as a double), as the library
     * reads it, else as a BigInt. BigInt arithmetic for every value made decoding several times slower.
     */
    numberVarUint() {
      const start = this.pos;
      let result = 0;
      let multiplier = 1;
      for (let count = 0; ; count++) {
        if (count === 10) throw new JazminFormatError('Varint too long');
        const b = this.byte();
        result += (b & 0x7f) * multiplier;
        multiplier *= 128;
        if (!(b & 0x80)) {
          if (count < 7) return result;
          this.pos = start;
          return this.bigVarUint();
        }
      }
    }

    /** Unsigned varint that must fit a safe integer (lengths, counts, offsets). */
    varUint() {
      const v = this.numberVarUint();
      if (typeof v === 'number') return v;
      if (v > BigInt(Number.MAX_SAFE_INTEGER)) throw new JazminFormatError('Value out of range');
      return Number(v);
    }

    /** Zigzag varint: a Number when it is safe, else a BigInt (as the library returns). */
    varInt() {
      const z = this.numberVarUint();
      if (typeof z === 'number') return z % 2 === 0 ? z / 2 : -(z + 1) / 2;
      const v = z & 1n ? -((z + 1n) >> 1n) : z >> 1n;
      return v >= BigInt(Number.MIN_SAFE_INTEGER) && v <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(v) : v;
    }

    string() {
      return fromUtf8.decode(this.bytes(this.varUint()));
    }

    get eof() {
      return this.pos === this.buf.length;
    }
  }

  const text = (bytes) => {
    if (!(bytes instanceof Uint8Array)) throw new JazminFormatError('Catalog: a field has the wrong wire type');
    return fromUtf8.decode(bytes);
  };
  const num = (v) => {
    if (typeof v !== 'number') throw new JazminFormatError('Catalog: a field has the wrong wire type');
    return v;
  };
  const bytesOf = (v) => {
    if (!(v instanceof Uint8Array)) throw new JazminFormatError('Catalog: a field has the wrong wire type');
    return v;
  };

  /** As the library's parseJsonText: uniqueNames for the JSON the reader uses itself (spec 2). */
  function parseJson(textValue, what, uniqueNames = false) {
    let value;
    try {
      value = JSON.parse(textValue);
    } catch {
      throw new JazminFormatError(`${what} is not valid JSON`);
    }
    if (uniqueNames && repeatsName(textValue)) throw new JazminFormatError(`${what} is not valid JSON: a name appears twice in one object`);
    return value;
  }

  /** Whether valid JSON text repeats a name in one object, comparing names with their escapes decoded. */
  function repeatsName(text) {
    const open = []; // per open object: the names seen in it; null for an open array
    let name = false; // the next string is a name
    let slash = text.indexOf('\\'); // the next backslash: there are none in most strings
    for (let i = 0; i < text.length; i++) {
      const c = text.charCodeAt(i);
      if (c === 34) { // '"': a string, which ends at the first quote unless a backslash comes before it
        let end = text.indexOf('"', i + 1);
        const escaped = slash !== -1 && slash < end;
        if (escaped) for (end = i + 1; text.charCodeAt(end) !== 34; end++) if (text.charCodeAt(end) === 92) end++;
        if (name) {
          const names = open[open.length - 1];
          const key = escaped ? JSON.parse(text.slice(i, end + 1)) : text.slice(i + 1, end);
          if (names.has(key)) return true;
          names.add(key);
          name = false;
        }
        i = end;
        if (escaped) slash = text.indexOf('\\', end);
      } else if (c === 123) { // '{'
        open.push(new Set());
        name = true;
      } else if (c === 91) open.push(null); // '['
      else if (c === 125 || c === 93) open.pop(); // '}' ']'
      else if (c === 44) name = open[open.length - 1] !== null; // ','
    }
    return false;
  }

  function dateFromMs(ms) {
    return new Date(msFromFile(ms));
  }

  /** A datetime read from a file, as milliseconds since 1970, checked as dateFromMs() does. */
  function msFromFile(ms) {
    const n = Number(ms);
    // The format holds only the proleptic Gregorian years 1 to 9999 (spec 5.1): 0001-01-01 to 9999-12-31 in UTC.
    if (!(n >= -62135596800000 && n <= 253402300799999)) throw new JazminFormatError('A datetime value is out of range');
    return n;
  }

  // ---- catalog (Protocol Buffers wire format, spec/jazmin.proto) ----------------------------------

  /** Calls onField(field, value) for each field: varints as Numbers, length-delimited fields as bytes. */
  function readMessage(bytes, onField) {
    const r = new Reader(bytesOf(bytes));
    while (!r.eof) {
      const tag = r.varUint();
      const field = Math.floor(tag / 8);
      if (field === 0) throw new JazminFormatError('Catalog message has an invalid field');
      switch (tag & 7) {
        case 0: onField(field, r.varUint()); break;
        case 1: r.bytes(8); break;
        case 2: onField(field, r.bytes(r.varUint())); break;
        case 5: r.bytes(4); break;
        default: throw new JazminFormatError(`Catalog: unsupported wire type ${tag & 7}`);
      }
    }
  }

  function readPacked(value) {
    if (typeof value === 'number') return [value];
    const r = new Reader(bytesOf(value));
    const out = [];
    while (!r.eof) out.push(r.varUint());
    return out;
  }

  const cumulative = (values) => {
    let total = 0;
    return values.map((v) => (total += v));
  };

  function readRef(bytes) {
    const ref = { offset: 0, length: 0, digest: null };
    readMessage(bytes, (f, v) => {
      if (f === 1) ref.offset = num(v);
      else if (f === 2) ref.length = num(v);
      else if (f === 3) ref.digest = bytesOf(v).slice();
    });
    return ref;
  }

  function readColumn(bytes, depth = 0) {
    if (depth > MAX_NESTING_DEPTH) throw new JazminFormatError(`Columns are nested more than ${MAX_NESTING_DEPTH} levels deep`);
    const c = { position: 0, name: '', type: '', nullable: true };
    readMessage(bytes, (f, v) => {
      if (f === 1) c.position = num(v);
      else if (f === 2) c.name = text(v);
      else if (f === 3) c.type = TYPE_NAMES[num(v)] || '';
      else if (f === 4) c.nullable = num(v) === 0;
      else if (f === 5) c.description = text(v);
      else if (f === 6) c.attributes = parseJson(text(v), 'Column attributes', true);
      else if (f === 7 && num(v) !== 0) throw new JazminFormatError(`Column '${c.name}' uses an unknown time unit`);
      else if (f === 8) (c.fields ??= []).push(readColumn(v, depth + 1)); // objects: their fields (spec 5.4)
      else if (f === 9) c.item = readColumn(v, depth + 1); // lists: their items
    });
    if (!c.type) throw new JazminFormatError(`Column '${c.name}' has an unknown type`);
    // A list has exactly its item, an object its fields (positions in order, names unique), nothing else.
    const shaped = c.type === 'list' ? c.item !== undefined && c.fields === undefined
      : c.type === 'object' ? c.item === undefined && c.fields?.length > 0 && c.fields.every((f, i) => f.position === i)
        && new Set(c.fields.map((f) => f.name)).size === c.fields.length
        : c.item === undefined && c.fields === undefined;
    if (!shaped) throw new JazminFormatError(`Column '${c.name}' has an invalid structure`);
    return c;
  }

  function readPartition(bytes) {
    const p = { id: new Uint8Array(0), segments: [] };
    readMessage(bytes, (f, v) => {
      if (f === 1) p.id = bytesOf(v).slice();
      else if (f === 2) p.segments.push(readRef(v));
    });
    return p;
  }

  function readIndexRef(bytes) {
    const ix = { column: '', kind: '', section: null, segment: 0 };
    readMessage(bytes, (f, v) => {
      if (f === 1) ix.column = text(v);
      else if (f === 2) ix.kind = text(v);
      else if (f === 3) ix.section = readRef(v);
      else if (f === 4) ix.segment = num(v);
    });
    return ix;
  }

  function readTable(bytes) {
    const t = {
      name: '', columnCount: 0, groups: [], sortedBy: [], partitionBy: '', rowCount: 0, deletedCount: 0, chunkCount: 0,
      partitions: [], partitionTable: null, deletes: null, indexes: [], sort: [],
    };
    readMessage(bytes, (f, v) => {
      switch (f) {
        case 1: t.name = text(v); break;
        case 2: t.columnCount = num(v); break;
        case 3: {
          const g = { name: '', columns: [], columnCount: 0, definitions: null };
          readMessage(v, (gf, gv) => {
            if (gf === 1) g.name = text(gv);
            else if (gf === 2) g.columns.push(readColumn(gv));
            else if (gf === 3) g.columnCount = num(gv);
            else if (gf === 4) g.definitions = readRef(gv);
          });
          t.groups.push(g);
          break;
        }
        case 4: t.sortedBy.push(text(v)); break;
        case 5: t.partitionBy = text(v); break;
        case 6: t.rowCount = num(v); break;
        case 7: t.deletedCount = num(v); break;
        case 8: t.chunkCount = num(v); break;
        case 9: t.partitions.push(readPartition(v)); break;
        case 10: t.partitionTable = readRef(v); break;
        case 11: t.indexes.push(readIndexRef(v)); break;
        case 12: t.deletes = readRef(v); break;
        case 13: { // other text orders (spec 6.7)
          const k = { column: '' };
          readMessage(v, (kf, kv) => {
            if (kf === 1) k.column = text(kv);
            else if (kf === 2 && num(kv)) k.nocase = true;
            else if (kf === 3 && num(kv)) k.natural = true;
          });
          t.sort.push(k);
          break;
        }
        default: break;
      }
    });
    return t;
  }

  // ---- limits per key on what a key may send back (spec 7.9.1), as the library reads them ------------------------

  /** Whether package.edit is well formed enough to use: a key and columns of names. */
  function editSettings(edit) {
    return edit !== null && typeof edit === 'object' && Array.isArray(edit.key) && edit.key.length > 0
      && (edit.columns === undefined || (Array.isArray(edit.columns) && edit.columns.every((c) => typeof c === 'string')));
  }

  /**
   * A key's stored limit: { edit, lost }. In a file with limits, none means an older release lost it; a limit with other
   * members or of another type can't be read; either way the key may send nothing. {} is no limit.
   */
  function readEditLimit(value, limitsFile) {
    if (value === undefined) return { edit: undefined, lost: limitsFile };
    const bad = { edit: undefined, lost: true };
    if (value === null || typeof value !== 'object' || Array.isArray(value)) return bad;
    const out = {};
    for (const [name, v] of Object.entries(value)) {
      if (name === 'columns') {
        if (!Array.isArray(v) || v.some((c) => typeof c !== 'string' || !c.length) || new Set(v).size !== v.length) return bad;
        out.columns = [...v];
      } else if (name === 'add' || name === 'delete') {
        if (typeof v !== 'boolean') return bad;
        out[name] = v;
      } else return bad;
    }
    const ordered = Object.fromEntries(['columns', 'add', 'delete'].filter((k) => k in out).map((k) => [k, out[k]]));
    return { edit: Object.keys(ordered).length ? ordered : undefined, lost: false };
  }

  /** The document's settings narrowed by a key's limit and the columns it sees (null: not known here). */
  function effectiveEdit(edit, limit, visible, lost) {
    if (lost) return { ...edit, columns: [], add: false, delete: false };
    return {
      ...edit,
      columns: (edit.columns ?? []).filter((c) => (!limit?.columns || limit.columns.includes(c)) && (!visible || visible.has(c))),
      add: edit.add === true && limit?.add !== false,
      delete: edit.delete === true && limit?.delete !== false,
    };
  }

  function readHeader(bytes) {
    const h = { readerFeatures: [], writerFeatures: [], metadata: '', tables: [], keyring: {}, files: null, access: null, deltas: [], appendCount: 0, created: 0, modified: 0 };
    readMessage(bytes, (f, v) => {
      switch (f) {
        case 1: h.readerFeatures.push(text(v)); break;
        case 2: h.writerFeatures.push(text(v)); break;
        case 3: h.created = num(v); break;
        case 4: h.modified = num(v); break;
        case 5: h.appendCount = num(v); break;
        case 6: h.metadata = text(v); break;
        case 7: h.tables.push(readTable(v)); break;
        case 8:
          readMessage(v, (kf, kv) => {
            const group = ['', 'data', 'index', 'files'][kf];
            if (group) h.keyring[group] = bytesOf(kv).slice();
          });
          break;
        case 9: {
          const files = { directories: [], package: '', segment: 0 };
          readMessage(v, (ff, fv) => {
            if (ff === 1) {
              const d = { group: '', section: null };
              readMessage(fv, (df, dv) => {
                if (df === 1) d.group = text(dv);
                else if (df === 2) d.section = readRef(dv);
              });
              files.directories.push(d);
            } else if (ff === 3) files.package = text(fv);
            else if (ff === 4) files.segment = num(fv);
          });
          h.files = files;
          break;
        }
        case 10: {
          const access = { ownerDirectory: null };
          readMessage(v, (af, av) => {
            if (af === 1) access.ownerDirectory = readRef(av);
          });
          h.access = access;
          break;
        }
        case 11: h.deltas.push(readRef(v)); break;
        default: break;
      }
    });
    return h;
  }

  /**
   * A chunk-directory segment (spec 6.3): one entry per chunk, with its parts (one per column group), and its
   * statistics blocks ({ columns, section }).
   */
  function readDirectory(bytes, groupCount) {
    let ordinals = [];
    let rowStarts = [];
    let rowCounts = [];
    let offsets = [];
    let lengths = [];
    let digests = null;
    const statistics = [];
    readMessage(bytes, (f, v) => {
      if (f === 1) ordinals = cumulative(readPacked(v));
      else if (f === 2) rowStarts = cumulative(readPacked(v));
      else if (f === 3) rowCounts = readPacked(v);
      else if (f === 4) offsets = cumulative(readPacked(v));
      else if (f === 5) lengths = readPacked(v);
      else if (f === 6) digests = bytesOf(v);
      else if (f === 7) {
        const block = { columns: [], section: null };
        readMessage(v, (bf, bv) => {
          if (bf === 1) block.columns = readPacked(bv);
          else if (bf === 2) block.section = readRef(bv);
        });
        statistics.push(block);
      }
    });
    const n = ordinals.length;
    if (rowStarts.length !== n || rowCounts.length !== n || offsets.length !== n * groupCount || lengths.length !== n * groupCount
      || (digests && digests.length !== n * groupCount * 32)) {
      throw new JazminFormatError('Chunk directory lists are inconsistent');
    }
    const chunks = ordinals.map((ordinal, i) => ({
      ordinal,
      rowStart: rowStarts[i],
      rowCount: rowCounts[i],
      parts: Array.from({ length: groupCount }, (_, g) => {
        const k = i * groupCount + g;
        return { offset: offsets[k], length: lengths[k], digest: digests ? digests.slice(k * 32, k * 32 + 32) : null };
      }),
    }));
    return { chunks, statistics };
  }

  /** A statistics section (spec 6.4): per column, null counts and bounds (key-form bytes) for each chunk. */
  function readStatistics(bytes) {
    const columns = [];
    readMessage(bytes, (f, v) => {
      if (f !== 1) return;
      const c = { nulls: [], min: [], max: [], leaves: [] };
      readMessage(v, (cf, cv) => {
        if (cf === 1) c.nulls = readPacked(cv);
        else if (cf === 2) c.min.push(bytesOf(cv));
        else if (cf === 3) c.max.push(bytesOf(cv));
        else if (cf === 4) { // a nested column's leaf (spec 6.4)
          const leaf = { path: [], counts: [], nulls: [], min: [], max: [] };
          readMessage(cv, (lf, lv) => {
            if (lf === 1) leaf.path = readPacked(lv);
            else if (lf === 2) leaf.counts = readPacked(lv);
            else if (lf === 3) leaf.nulls = readPacked(lv);
            else if (lf === 4) leaf.min.push(bytesOf(lv));
            else if (lf === 5) leaf.max.push(bytesOf(lv));
          });
          c.leaves.push(leaf);
        }
      });
      columns.push(c);
    });
    return columns;
  }

  /**
   * What viewers may do with a file (spec 6.8): the actions this reader knows, of the right types (as the library's
   * readActions): open, save, print, image, list (true or false), pdf (true, false, or the page settings).
   */
  const FILE_FLAGS = ['open', 'save', 'print', 'image', 'list'];

  function fileActions(actions) {
    if (actions === null || typeof actions !== 'object' || Array.isArray(actions)) return undefined;
    const out = {};
    for (const name of FILE_FLAGS) if (typeof actions[name] === 'boolean') out[name] = actions[name];
    if (typeof actions.pdf === 'boolean' || (actions.pdf !== null && typeof actions.pdf === 'object' && !Array.isArray(actions.pdf))) out.pdf = actions.pdf;
    return Object.keys(out).length ? out : undefined;
  }

  /**
   * A page in a file group's directory (spec 6.8), as the library's readPage: members of the wrong type left out; none
   * without a title.
   */
  function pageOf(page) {
    if (page === null || typeof page !== 'object' || Array.isArray(page) || typeof page.title !== 'string') return undefined;
    const out = { title: page.title };
    if (page.online === 'required' || page.online === 'optional') out.online = page.online;
    if (typeof page.table === 'string') out.table = page.table;
    if (page.pdf !== null && typeof page.pdf === 'object' && !Array.isArray(page.pdf)) out.pdf = page.pdf;
    if (page.actions !== null && typeof page.actions === 'object' && !Array.isArray(page.actions)) {
      const actions = Object.fromEntries(['print', 'pdf', 'image'].filter((a) => typeof page.actions[a] === 'boolean').map((a) => [a, page.actions[a]]));
      if (Object.keys(actions).length) out.actions = actions;
    }
    if (Number.isInteger(page.order)) out.order = page.order;
    return out;
  }

  /**
   * Actions seen through two file groups, as one (as the library's mergeActions): allowed when either allows (an action
   * left out is allowed); page settings for PDFs are the first's that allows them.
   */
  function mergeActions(a, b) {
    if (!a || !b) return undefined;
    const out = {};
    for (const name of FILE_FLAGS) if (name in a && name in b) out[name] = a[name] || b[name];
    if ('pdf' in a && 'pdf' in b) out.pdf = a.pdf === false ? b.pdf : a.pdf;
    return Object.keys(out).length ? out : undefined;
  }

  /** A sorted index's directory (spec 8.1): its pages ({ first, count, offset, length, digest }) and null postings. */
  function readIndexDirectory(bytes) {
    const firsts = [];
    let counts = [];
    let offsets = [];
    let lengths = [];
    let digests = null;
    let nulls = null;
    readMessage(bytes, (f, v) => {
      if (f === 1) firsts.push(bytesOf(v));
      else if (f === 2) counts = readPacked(v);
      else if (f === 3) offsets = cumulative(readPacked(v));
      else if (f === 4) lengths = readPacked(v);
      else if (f === 5) digests = bytesOf(v);
      else if (f === 6) nulls = readRef(v);
    });
    const n = firsts.length;
    if (counts.length !== n || offsets.length !== n || lengths.length !== n || (digests && digests.length !== n * 32)) {
      throw new JazminFormatError('Index directory lists are inconsistent');
    }
    return {
      pages: firsts.map((first, i) => ({ first, count: counts[i], offset: offsets[i], length: lengths[i], digest: digests ? digests.slice(i * 32, i * 32 + 32) : null })),
      nulls,
    };
  }

  function readPartitionList(bytes) {
    const partitions = [];
    readMessage(bytes, (f, v) => {
      if (f === 1) partitions.push(readPartition(v));
    });
    return partitions;
  }

  function readDelta(bytes) {
    const tables = [];
    readMessage(bytes, (f, v) => {
      if (f !== 1) return;
      const t = { table: 0, partitions: [] };
      readMessage(v, (tf, tv) => {
        if (tf === 1) t.table = num(tv);
        else if (tf === 2) t.partitions.push(readPartition(tv));
      });
      tables.push(t);
    });
    return tables;
  }

  /** Postings: count, then differences between ascending row ids. */
  function readPostings(r) {
    const count = r.varUint();
    if (count > r.remaining) throw new JazminFormatError('Postings are truncated');
    const ids = new Array(count);
    let previous = 0;
    for (let i = 0; i < count; i++) {
      previous += r.varUint();
      if (previous > Number.MAX_SAFE_INTEGER) throw new JazminFormatError('A row id is out of range');
      ids[i] = previous;
    }
    return ids;
  }

  /** A postings section (deleted rows, null cells): encoding byte, then postings. */
  function readPostingsSection(bytes, what = 'Deleted rows') {
    const r = new Reader(bytes);
    if (r.byte() !== 0) throw new JazminFormatError(`${what} use an encoding this reader does not support`);
    const ids = readPostings(r);
    if (!r.eof) throw new JazminFormatError(`${what} have trailing bytes`);
    return ids;
  }

  /** A file directory's saved export shapes (spec 6.8): its well-formed entries; others are ignored, as other members. */
  function directoryShapes(d) {
    if (!Array.isArray(d.shapes)) return [];
    return d.shapes.filter((s) => s !== null && typeof s === 'object' && typeof s.name === 'string' && s.name !== ''
      && s.shape !== null && typeof s.shape === 'object' && !Array.isArray(s.shape)
      && (s.description === undefined || typeof s.description === 'string') && (s.default === undefined || typeof s.default === 'boolean')
      && (s.table === undefined || typeof s.table === 'string')
      && (s.groups === undefined || (Array.isArray(s.groups) && s.groups.every((g) => typeof g === 'string'))));
  }

  function checkFileDirectory(d) {
    const ok = (test) => {
      if (!test) throw new JazminFormatError('An embedded-file directory is malformed');
    };
    const count = (v) => Number.isSafeInteger(v) && v >= 0;
    ok(d && typeof d === 'object' && Array.isArray(d.files) && Array.isArray(d.contents));
    for (const c of d.contents) {
      ok(c && count(c.id) && count(c.size) && typeof c.sha256 === 'string' && Array.isArray(c.blocks));
      ok(count(c.blockSize) && c.blockSize > 0 && c.blocks.length === Math.ceil(c.size / c.blockSize));
      ok(c.key === undefined || typeof c.key === 'string');
      ok(c.lock === undefined || (typeof c.lock === 'string' && c.key === undefined));
      for (const b of c.blocks) ok(b && count(b.offset) && count(b.length) && (b.digest === undefined || typeof b.digest === 'string'));
    }
    for (const f of d.files) {
      ok(f && typeof f.path === 'string' && typeof f.type === 'string' && count(f.content));
      ok(f.groups === undefined || (Array.isArray(f.groups) && f.groups.every((g) => typeof g === 'string')));
    }
    ok(d.locks === undefined || Array.isArray(d.locks));
    for (const l of d.locks ?? []) {
      ok(l && typeof l.id === 'string' && LOCK_KINDS.includes(l.kind) && typeof l.salt === 'string');
      ok(l.keys && typeof l.keys === 'object' && Object.values(l.keys).every((k) => typeof k === 'string'));
    }
    return d;
  }

  // ---- columnar chunks (spec 5.4) --------------------------------------------------------------

  function formatDecimal(m, s) {
    const negative = m < 0n;
    const digits = (negative ? -m : m).toString().padStart(s + 1, '0');
    const t = s ? `${digits.slice(0, -s)}.${digits.slice(-s)}` : digits;
    return negative ? `-${t}` : t;
  }

  /** A decimal: varint scale, then the integer m as a zigzag varint of any size (spec 5.1). */
  function readDecimal(r) {
    const s = r.varUint();
    if (s > 255) throw new JazminFormatError('Decimal scale is invalid');
    const z = r.bigVarUint(132);
    return formatDecimal(z & 1n ? -((z + 1n) >> 1n) : z >> 1n, s);
  }

  function readPlain(r, type) {
    switch (type) {
      case 'bool': return r.byte() !== 0;
      case 'int': return r.varInt();
      case 'datetime': return dateFromMs(r.varInt());
      case 'float': return r.float64();
      case 'binary': return r.bytes(r.varUint()).slice();
      case 'json': return parseJson(r.string(), 'A json value');
      case 'decimal': return readDecimal(r);
      default: return r.string();
    }
  }

  /** Passes over one plain value of a type, making nothing. */
  function skipPlain(r, type) {
    if (type !== 'decimal') {
      r.bytes(r.varUint()); // string, json and binary: a length, then bytes
      return undefined;
    }
    if (r.varUint() > 255) throw new JazminFormatError('Decimal scale is invalid');
    for (let n = 1; (r.byte() & 0x80) !== 0; n++) if (n >= 19) throw new JazminFormatError('Decimal is too long'); // up to 132 bits
    return undefined;
  }

  const MADE_PER_ROW = new Set(['string', 'decimal', 'json', 'binary']); // values worth skipping for rows not returned

  /**
   * Decodes a columnar chunk payload into one array of values per column (null for null). `wanted[j] === false`
   * skips column j (left undefined) without decoding it. With `datesAsMs`, datetimes are milliseconds since 1970
   * instead of Date objects (for column arrays: no object per value). With `rows` (by row: truthy for the rows a query
   * returns), plain text, decimal, json and binary values are made only for those rows; the others are left undefined.
   */
  function decodeColumnar(raw, types, rowCount, ordinal, wanted, datesAsMs = false, rows = null) {
    if (!Number.isSafeInteger(rowCount) || rowCount < 0 || (rowCount > 0 && rowCount > raw.length * 8)) {
      throw new JazminFormatError(`Chunk ${ordinal}: row count does not match its size`);
    }
    const reader = new Reader(raw);
    const columns = new Array(types.length);
    for (let j = 0; j < types.length; j++) {
      const length = reader.varUint();
      const end = reader.pos + length;
      if (length < 1 || end > raw.length) throw new JazminFormatError(`Chunk ${ordinal}: invalid stream length`);
      if (!wanted || wanted[j]) columns[j] = decodeStream(raw, reader.pos, end, types[j], rowCount, ordinal, datesAsMs, rows);
      reader.pos = end;
    }
    if (!reader.eof) throw new JazminFormatError(`Chunk ${ordinal} has trailing bytes`);
    return columns;
  }

  /**
   * decodeColumnar for a few rows of a chunk (as the library's decodeColumnarAt): the rows at `positions` (ascending,
   * distinct), one array per wanted column with one value per position.
   */
  function decodeColumnarAt(raw, types, rowCount, ordinal, wanted, positions, datesAsMs = false) {
    if (!Number.isSafeInteger(rowCount) || rowCount < 0 || (rowCount > 0 && rowCount > raw.length * 8)) {
      throw new JazminFormatError(`Chunk ${ordinal}: row count does not match its size`);
    }
    const reader = new Reader(raw);
    const columns = new Array(types.length);
    for (let j = 0; j < types.length; j++) {
      const length = reader.varUint();
      const end = reader.pos + length;
      if (length < 1 || end > raw.length) throw new JazminFormatError(`Chunk ${ordinal}: invalid stream length`);
      if (!wanted || wanted[j]) columns[j] = decodeAt(raw, reader.pos, end, types[j], rowCount, positions, ordinal, datesAsMs);
      reader.pos = end;
    }
    if (!reader.eof) throw new JazminFormatError(`Chunk ${ordinal} has trailing bytes`);
    return columns;
  }

  /** Passes over one plain value of a type, making nothing. */
  function skipValue(r, type) {
    switch (type) {
      case 'bool': r.byte(); break;
      case 'int': case 'datetime': r.varInt(); break;
      case 'float': r.float64(); break;
      default: skipPlain(r, type); // string, json, binary and decimal
    }
  }

  /**
   * The entries at `positions` (ascending, distinct, each under `entries`) of one stream at raw[start, end), one value
   * each, null for null (as the library's decodeAt): the values between them are passed over without being made, and
   * those after the last are not read. The rest of the stream is not checked (decodeStream checks whole streams).
   * Lists and objects are decoded whole.
   */
  function decodeAt(raw, start, end, type, entries, positions, ordinal, datesAsMs) {
    if (typeof type === 'object') {
      const all = decodeStream(raw, start, end, type, entries, ordinal, datesAsMs);
      return positions.map((e) => all[e]);
    }
    const r = new Reader(raw.subarray(0, end), start);
    const flags = r.byte();
    if (flags & 0xe0) throw new JazminFormatError(`Chunk ${ordinal}: reserved stream flags are set`);
    if ((flags & 0x0f) === ENCODING.nested) throw new JazminFormatError(`Chunk ${ordinal}: encoding ${flags & 0x0f} is not valid for a ${type} column`);
    const nulls = flags & HAS_NULLS ? r.bytes((entries + 7) >> 3) : null;
    const isNull = (e) => nulls !== null && (nulls[e >> 3] & (1 << (e & 7))) !== 0;
    const out = new Array(positions.length).fill(null);
    const last = positions.length ? positions[positions.length - 1] : -1;
    const date = datesAsMs ? msFromFile : dateFromMs;
    let p = 0; // the next position
    switch (flags & 0x0f) {
      case ENCODING.plain:
        for (let e = 0; e <= last; e++) {
          if (isNull(e)) {
            if (e === positions[p]) p++;
          } else if (e !== positions[p]) skipValue(r, type);
          else out[p++] = type === 'datetime' ? date(r.varInt()) : readPlain(r, type);
        }
        break;
      case ENCODING.delta: {
        let prev = 0;
        for (let e = 0, i = 0; e <= last; e++) {
          if (isNull(e)) {
            if (e === positions[p]) p++;
            continue;
          }
          const d = r.varInt();
          let v;
          if (i++ === 0) v = d;
          else if (typeof prev === 'number' && typeof d === 'number' && Number.isSafeInteger(prev + d)) v = prev + d;
          else {
            const big = BigInt(prev) + BigInt(d);
            v = big >= BigInt(Number.MIN_SAFE_INTEGER) && big <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(big) : big;
          }
          prev = v;
          if (e === positions[p]) out[p++] = type === 'datetime' ? date(v) : v;
        }
        break;
      }
      case ENCODING.dictionary: {
        // Where each entry starts; only the entries these values use are made, once each.
        const k = r.varUint();
        if (k < 1 || k > end - r.pos) throw new JazminFormatError(`Chunk ${ordinal}: invalid dictionary size`);
        const offsets = new Array(k);
        for (let i = 0; i < k; i++) {
          offsets[i] = r.pos;
          skipPlain(r, type === 'decimal' ? 'decimal' : 'string');
        }
        const made = new Array(k); // entry -> its value, made when first used
        for (let e = 0; e <= last; e++) {
          if (isNull(e)) {
            if (e === positions[p]) p++;
            continue;
          }
          const id = r.varUint();
          if (id >= k) throw new JazminFormatError(`Chunk ${ordinal}: dictionary index out of range`);
          if (e !== positions[p]) continue;
          let value = made[id];
          if (value === undefined) {
            const entry = new Reader(r.buf, offsets[id]);
            made[id] = value = type === 'decimal' ? readDecimal(entry) : entry.string();
          }
          out[p++] = value;
        }
        break;
      }
      case ENCODING.bitmap: {
        let count = entries;
        if (nulls) for (let e = 0; e < entries; e++) if (isNull(e)) count--;
        const bits = r.bytes((count + 7) >> 3);
        for (let e = 0, i = 0; e <= last; e++) {
          if (isNull(e)) {
            if (e === positions[p]) p++;
            continue;
          }
          if (e === positions[p]) out[p++] = (bits[i >> 3] & (1 << (i & 7))) !== 0;
          i++;
        }
        break;
      }
      case ENCODING.scaled:
        for (let e = 0; e <= last; e++) {
          if (isNull(e)) {
            if (e === positions[p]) p++;
            continue;
          }
          const s = r.byte();
          let v;
          if (s === 255) v = r.float64();
          else if (s <= 22) v = Number(r.varInt()) / POW10[s];
          else throw new JazminFormatError(`Chunk ${ordinal}: invalid scale ${s}`);
          if (e === positions[p]) out[p++] = v;
        }
        break;
      default:
        throw new JazminFormatError(`Chunk ${ordinal}: unknown encoding ${flags & 0x0f}`);
    }
    return out;
  }

  /** What decodeColumnar needs for a column: its type, or a list's or object's definition. */
  const streamType = (c) => (isNested(c.type) ? c : c.type);

  /** One stream at raw[start, end) (after its length) over `rowCount` entries: one value per entry, null for null. */
  function decodeStream(raw, start, end, type, rowCount, ordinal, datesAsMs, rows = null) {
    const r = new Reader(raw.subarray(0, end), start);
    const flags = r.byte();
    if (flags & 0xe0) throw new JazminFormatError(`Chunk ${ordinal}: reserved stream flags are set`);
    const nulls = flags & HAS_NULLS ? r.bytes((rowCount + 7) >> 3) : null;
    if (typeof type === 'object' || (flags & 0x0f) === ENCODING.nested) {
      if (typeof type !== 'object' || (flags & 0x0f) !== ENCODING.nested) throw new JazminFormatError(`Chunk ${ordinal}: encoding ${flags & 0x0f} is not valid for a ${type.type ?? type} column`);
      return decodeNested(r, end, type, rowCount, nulls, ordinal);
    }
    const isNull = (i) => nulls !== null && (nulls[i >> 3] & (1 << (i & 7))) !== 0;
    let count = rowCount;
    if (nulls) for (let i = 0; i < rowCount; i++) if (isNull(i)) count--;
    const values = new Array(count);
    switch (flags & 0x0f) {
      case ENCODING.plain:
        if (datesAsMs && type === 'datetime') for (let i = 0; i < count; i++) values[i] = msFromFile(r.varInt());
        else if (rows && MADE_PER_ROW.has(type)) {
          for (let e = 0, i = 0; i < count; e++) {
            if (isNull(e)) continue;
            values[i++] = rows[e] ? readPlain(r, type) : skipPlain(r, type);
          }
        } else for (let i = 0; i < count; i++) values[i] = readPlain(r, type);
        break;
      case ENCODING.delta: {
        // Numbers while the running sum stays exact; BigInt beyond ±2^53 (as the library's decoder).
        let prev = 0;
        for (let i = 0; i < count; i++) {
          const d = r.varInt();
          let v;
          if (typeof prev === 'number' && typeof d === 'number' && Number.isSafeInteger(prev + d)) v = prev + d;
          else {
            const big = BigInt(prev) + BigInt(d);
            v = big >= BigInt(Number.MIN_SAFE_INTEGER) && big <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(big) : big;
          }
          prev = v;
          values[i] = type !== 'datetime' ? v : datesAsMs ? msFromFile(v) : dateFromMs(v);
        }
        break;
      }
      case ENCODING.dictionary: {
        const k = r.varUint();
        if (k < 1 || k > end - r.pos) throw new JazminFormatError(`Chunk ${ordinal}: invalid dictionary size`);
        const entries = Array.from({ length: k }, () => (type === 'decimal' ? readDecimal(r) : r.string()));
        for (let i = 0; i < count; i++) {
          const id = r.varUint();
          if (id >= entries.length) throw new JazminFormatError(`Chunk ${ordinal}: dictionary index out of range`);
          values[i] = entries[id];
        }
        break;
      }
      case ENCODING.bitmap: {
        const bits = r.bytes((count + 7) >> 3);
        for (let i = 0; i < count; i++) values[i] = (bits[i >> 3] & (1 << (i & 7))) !== 0;
        break;
      }
      case ENCODING.scaled:
        for (let i = 0; i < count; i++) {
          const s = r.byte();
          if (s === 255) values[i] = r.float64();
          else if (s <= 22) values[i] = Number(r.varInt()) / POW10[s];
          else throw new JazminFormatError(`Chunk ${ordinal}: invalid scale ${s}`);
        }
        break;
      default:
        throw new JazminFormatError(`Chunk ${ordinal}: unknown encoding ${flags & 0x0f}`);
    }
    if (r.pos !== end) throw new JazminFormatError(`Chunk ${ordinal}: stream length does not match its contents`);
    if (!nulls) return values;
    const full = new Array(rowCount);
    for (let i = 0, k = 0; i < rowCount; i++) full[i] = isNull(i) ? null : values[k++];
    return full;
  }

  /** Where the part stream that starts at `r.pos` (its length first) ends; `r` is moved to its start. */
  function partEnd(r, end, ordinal) {
    const length = r.varUint();
    if (typeof length !== 'number' || length < 1 || r.pos + length > end) throw new JazminFormatError(`Chunk ${ordinal}: invalid stream length`);
    return r.pos + length;
  }

  /**
   * A list or object column's values (spec 5.4), from its body at `r.pos`: after its own nulls, a list holds a lengths
   * stream (ints without nulls, one per list that is not null) and an items stream; an object one stream per field.
   */
  function decodeNested(r, end, column, entries, nulls, ordinal) {
    const raw = r.buf;
    const isNull = (e) => nulls !== null && (nulls[e >> 3] & (1 << (e & 7))) !== 0;
    let present = entries;
    if (nulls) for (let e = 0; e < entries; e++) if (isNull(e)) present--;
    const part = (child, count) => {
      if (r.pos === end) { // a field added after this chunk was written (spec 5.4): null for each entry
        if (!child.nullable) throw new JazminFormatError(`Chunk ${ordinal}: field '${child.name}' may not be null but has no stream`);
        return child.unread ? null : new Array(count).fill(null);
      }
      const at = partEnd(r, end, ordinal);
      if (count > (at - r.pos) * 8 + 8) throw new JazminFormatError(`Chunk ${ordinal}: entry count does not match its size`);
      // A field a filter does not read (unread) is passed over: its stream has its length.
      const values = child.unread ? null : decodeStream(raw, r.pos, at, streamType(child), count, ordinal, false);
      r.pos = at;
      return values;
    };
    const out = new Array(entries);
    if (column.type === 'list') {
      const at = partEnd(r, end, ordinal);
      const lr = new Reader(raw.subarray(0, at), r.pos);
      const flags = lr.byte();
      if ((flags & 0xf0) !== 0 || ((flags & 0x0f) !== ENCODING.plain && (flags & 0x0f) !== ENCODING.delta) || present > at - lr.pos) {
        throw new JazminFormatError(`Chunk ${ordinal}: list lengths are not valid`);
      }
      const lengths = new Array(present);
      let total = 0;
      for (let k = 0, previous = 0; k < present; k++) {
        let v = lr.varInt();
        if (typeof v !== 'number') throw new JazminFormatError(`Chunk ${ordinal}: list lengths are not valid`);
        if ((flags & 0x0f) === ENCODING.delta && k > 0) v += previous;
        if (!Number.isSafeInteger(v) || v < 0) throw new JazminFormatError(`Chunk ${ordinal}: list lengths are not valid`);
        lengths[k] = previous = v;
        total += v;
      }
      if (lr.pos !== at) throw new JazminFormatError(`Chunk ${ordinal}: stream length does not match its contents`);
      if (total > 2 ** 31 - 1) throw new JazminFormatError(`Chunk ${ordinal}: too many list items`);
      r.pos = at;
      const items = part(column.item, total);
      for (let e = 0, k = 0, i = 0; e < entries; e++) {
        if (isNull(e)) out[e] = null;
        else {
          out[e] = items.slice(i, i + lengths[k]);
          i += lengths[k++];
        }
      }
    } else {
      const parts = column.fields.map((f) => part(f, present));
      const read = column.fields.flatMap((f, i) => (f.unread ? [] : [i])); // unread fields are left out of the objects
      for (let e = 0, k = 0; e < entries; e++) {
        if (isNull(e)) {
          out[e] = null;
          continue;
        }
        const object = {};
        for (const i of read) setField(object, column.fields[i].name, parts[i][k]);
        out[e] = object;
        k++;
      }
    }
    if (r.pos !== end) throw new JazminFormatError(`Chunk ${ordinal}: stream length does not match its contents`);
    return out;
  }

  // ---- filters (spec 9) ----------------------------------------------------------------------------

  const OPS = new Set(['eq', 'ne', 'gt', 'gte', 'lt', 'lte', 'in', 'contains', 'icontains', 'startsWith', 'isNull', 'any', 'all', 'match']);
  const STRING_OPS = new Set(['contains', 'icontains', 'startsWith']);

  /** A comparable form of a value of a column type: numbers and BigInts, ms for dates, [m, s] for decimals, text, booleans. */
  function keyOf(type, value) {
    switch (type) {
      case 'int': {
        const n = typeof value === 'bigint' ? value : typeof value === 'string' ? BigInt(value) : BigInt(Math.trunc(Number(value)));
        return n >= BigInt(Number.MIN_SAFE_INTEGER) && n <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(n) : n;
      }
      case 'float': return Number(value);
      case 'datetime': return value instanceof Date ? value.getTime() : typeof value === 'number' ? value : Date.parse(value);
      case 'decimal': {
        const m = /^(-?)(\d+)(?:\.(\d+))?$/.exec(String(value).trim());
        if (!m) throw new JazminError(`'${value}' is not a decimal`);
        return { sign: m[1] ? -1n : 1n, digits: BigInt(m[2] + (m[3] ?? '')), scale: (m[3] ?? '').length };
      }
      case 'bool': return Boolean(value);
      default: return String(value);
    }
  }

  /** A key's identity for hash sets: equal keys share it (decimals by value: 7.5 and 7.50 alike). */
  function keyHash(type, key) {
    if (type !== 'decimal') return key;
    let { digits, scale } = key;
    while (scale > 0 && digits % 10n === 0n) {
      digits /= 10n;
      scale--;
    }
    return digits === 0n ? '0' : `${key.sign < 0n ? '-' : ''}${digits}e${scale}`;
  }

  /**
   * An `in` list's keys as a hash set (to check rows) and in order (to check chunk statistics), as in the library's
   * filter.js. Null and NaN are left out: they equal nothing.
   */
  function inKeys(type, operand) {
    const usable = new Map();
    for (const v of operand) {
      if (v === null || v === undefined) continue;
      const key = keyOf(type, v);
      if (typeof key === 'number' && Number.isNaN(key)) continue;
      usable.set(keyHash(type, key), key);
    }
    return { set: new Set(usable.keys()), sorted: [...usable.values()].sort((a, b) => compare(type, a, b)) };
  }

  function compare(type, a, b) {
    if (type === 'decimal') {
      const scale = Math.max(a.scale, b.scale);
      const x = a.sign * a.digits * 10n ** BigInt(scale - a.scale);
      const y = b.sign * b.digits * 10n ** BigInt(scale - b.scale);
      return x < y ? -1 : x > y ? 1 : 0;
    }
    if (typeof a === 'bigint' || typeof b === 'bigint') {
      const x = BigInt(a);
      const y = BigInt(b);
      return x < y ? -1 : x > y ? 1 : 0;
    }
    return a < b ? -1 : a > b ? 1 : 0;
  }

  /** Compiles a filter (spec 9) for these columns into a predicate over row objects. */
  function compileFilter(filter, columns) {
    if (filter === null || filter === undefined) return () => true;
    if (typeof filter !== 'object' || Array.isArray(filter)) throw new JazminError('A filter must be an object');
    const byName = new Map(columns.map((c) => [c.name, c]));
    const parts = [];
    for (const [key, spec] of Object.entries(filter)) {
      if (key === 'and' || key === 'or') {
        if (!Array.isArray(spec)) throw new JazminError(`'${key}' takes an array of filters`);
        const items = spec.map((f) => compileFilter(f, columns));
        parts.push(key === 'and' ? allOf(items) : anyOf(items));
      } else if (key === 'not') {
        const inner = compileFilter(spec, columns);
        parts.push((row) => !inner(row));
      } else {
        const column = byName.get(key);
        if (!column) throw new JazminError(`unknown column '${key}'`);
        const conditions = spec === null ? { isNull: true }
          : typeof spec === 'object' && !(spec instanceof Date) && !Array.isArray(spec) ? spec : { eq: spec };
        for (const [op, operand] of Object.entries(conditions)) {
          if (!OPS.has(op)) throw new JazminError(`unknown operator '${op}'`);
          if (STRING_OPS.has(op) && column.type !== 'string') throw new JazminError(`'${op}' applies to string columns only`);
          parts.push(condition(column, op, operand));
        }
      }
    }
    return allOf(parts);
  }

  // Plain loops: `every` and `some` would make a closure for every row checked.
  function allOf(predicates) {
    return (row) => {
      for (let i = 0; i < predicates.length; i++) if (!predicates[i](row)) return false;
      return true;
    };
  }

  function anyOf(predicates) {
    return (row) => {
      for (let i = 0; i < predicates.length; i++) if (predicates[i](row)) return true;
      return false;
    };
  }

  function condition(column, op, operand) {
    const { name, type } = column;
    if (op === 'any' || op === 'all' || op === 'match') {
      // Nested columns (spec 9.2): match on an object's fields; any / all on a list's items (the same item meets every
      // condition of one filter). A null list or object matches nothing; an empty list fails any, passes all.
      const isMatch = op === 'match';
      if (type !== (isMatch ? 'object' : 'list')) throw new JazminError(`'${op}' only applies to ${isMatch ? 'object' : 'list'} columns, and '${name}' is a ${type}`);
      const part = isMatch ? column : column.item;
      const objects = part.type === 'object';
      const test = objects ? compileFilter(operand, part.fields) : compileFilter({ '': operand }, [{ ...part, name: '' }]);
      if (isMatch) return (row) => row[name] != null && test(row[name]);
      const probe = { '': null }; // the item itself, filled again for each item (no object per item)
      const check = objects ? (item) => item != null && test(item) : (item) => {
        probe[''] = item ?? null;
        return test(probe);
      };
      return (row) => Array.isArray(row[name]) && (op === 'any' ? row[name].some(check) : row[name].every(check));
    }
    if ((op === 'eq' || op === 'ne') && (operand === null || operand === undefined)) return condition(column, 'isNull', op === 'eq');
    if (op === 'isNull') return (row) => (row[name] === null || row[name] === undefined) === Boolean(operand);
    if (op === 'contains') return (row) => row[name] != null && row[name].includes(operand);
    if (op === 'icontains') {
      const folded = foldCase(String(operand));
      return (row) => row[name] != null && foldCase(row[name]).includes(folded);
    }
    if (op === 'startsWith') return (row) => row[name] != null && row[name].startsWith(operand);
    if (op === 'in') {
      if (!Array.isArray(operand)) throw new JazminError(`'in' takes an array`);
      const { set } = inKeys(type, operand);
      return (row) => row[name] != null && set.has(keyHash(type, keyOf(type, row[name])));
    }
    const key = keyOf(type, operand);
    const test = { eq: (c) => c === 0, ne: (c) => c !== 0, gt: (c) => c > 0, gte: (c) => c >= 0, lt: (c) => c < 0, lte: (c) => c <= 0 }[op];
    return (row) => row[name] != null && test(keyCompare(type, keyOf(type, row[name]), key)); // NaN matches no comparison but ne
  }

  // ---- query planning: statistics, sort order and indexes (as the library does, spec 6.4, 8, 9) --------

  const ORDERED_TYPES = new Set(['int', 'float', 'decimal', 'string', 'datetime', 'bool']);
  const RANGE_OPS = new Set(['gt', 'gte', 'lt', 'lte']);
  // A few rows of a chunk (index candidates, or matching rows) are decoded on their own when they are at most this share
  // of its rows. The library's reader uses 1/8; here decoding row by row costs relatively more, and at 1/8 queries were
  // a little slower than decoding whole columns.
  const FEW_ROWS = 1 / 32;
  const SMALL_LOOKUP_BYTES = 8 * 1024; // index lookups this small are always made: the bytes are negligible
  const PAGES_CACHED = 8; // decoded pages kept per sorted index

  /** Compares two keys of a column type; NaN when a float key is NaN (NaN matches nothing). */
  function keyCompare(type, a, b) {
    if (type === 'float' && (Number.isNaN(a) || Number.isNaN(b))) return NaN;
    return compare(type, a, b);
  }

  /** A value in the value encoding (spec 5.1), as a key. */
  function readKey(r, type) {
    switch (type) {
      case 'bool': return r.byte() !== 0;
      case 'int': return r.varInt();
      case 'float': return r.float64();
      case 'decimal': return keyOf('decimal', readDecimal(r));
      case 'datetime': return r.varInt();
      default: return r.string();
    }
  }

  /** A statistics or index-directory bound (spec 6.5): strings are bare UTF-8; empty means unbounded. */
  function decodeBound(type, bytes) {
    if (bytes.length === 0) return undefined;
    if (type === 'string') return fromUtf8.decode(bytes);
    return readKey(new Reader(bytes), type);
  }

  /**
   * A filter as a tree for planning, parsed by the same rules as compileFilter (which checks it first):
   * { kind: 'and' | 'or', items } | { kind: 'not', item } | { kind: 'leaf', column, op, value } (values as keys)
   * | { kind: 'nested', column, op: 'any' | 'all' | 'match', inner, part } (inner: a plan of `part`, the object's fields
   * or the list's item, by position; the item itself at position 0).
   */
  function planOf(filter, columns) {
    if (filter === null || filter === undefined) return null;
    const byName = new Map(columns.map((c) => [c.name, c]));
    const node = (f) => {
      const items = [];
      for (const [key, spec] of Object.entries(f)) {
        if (key === 'and' || key === 'or') items.push({ kind: key, items: spec.map(node) });
        else if (key === 'not') items.push({ kind: 'not', item: node(spec) });
        else {
          const column = byName.get(key);
          const conditions = spec === null ? { isNull: true }
            : typeof spec === 'object' && !(spec instanceof Date) && !Array.isArray(spec) ? spec : { eq: spec };
          for (const [op, operand] of Object.entries(conditions)) items.push(planLeaf(column, op, operand));
        }
      }
      return items.length === 1 ? items[0] : { kind: 'and', items };
    };
    return node(filter);
  }

  function planLeaf(column, op, operand) {
    if (op === 'any' || op === 'all' || op === 'match') {
      const part = op === 'match' ? column : column.item;
      const inner = part.type === 'object'
        ? planOf(operand, part.fields.map((f, i) => ({ ...f, position: i })))
        : planOf({ '': operand }, [{ ...part, name: '', position: 0 }]);
      return { kind: 'nested', column, op, inner, part };
    }
    const leaf = { kind: 'leaf', column, op };
    if ((op === 'eq' || op === 'ne') && (operand === null || operand === undefined)) return { ...leaf, op: 'isNull', value: op === 'eq' };
    if (op === 'isNull') return { ...leaf, value: Boolean(operand) };
    if (STRING_OPS.has(op)) return { ...leaf, value: String(operand) };
    if (!ORDERED_TYPES.has(column.type)) return { ...leaf, op: 'opaque' }; // binary / json: not planned
    if (op === 'in') return { ...leaf, value: operand.filter((v) => v !== null && v !== undefined).map((v) => keyOf(column.type, v)), ...inKeys(column.type, operand) };
    return { ...leaf, value: keyOf(column.type, operand) };
  }

  /**
   * The rows a query is bounded to, as rowBounds in the library's reader.js (spec 9.6): `offset` and `limit` are whole
   * numbers that are not negative; one that is not given (undefined, or null) bounds nothing, and `limit: Infinity`
   * says "no limit" too. Anything else is refused before a row is given. Gives the options with a null taken out.
   */
  function rowBounds(options) {
    const { offset, limit } = options;
    if (offset !== undefined && offset !== null && !(Number.isSafeInteger(offset) && offset >= 0)) {
      throw new JazminValidationError('offset must be a whole number that is not negative');
    }
    if (limit !== undefined && limit !== null && limit !== Infinity && !(Number.isSafeInteger(limit) && limit >= 0)) {
      throw new JazminValidationError('limit must be a whole number that is not negative');
    }
    return offset === null || limit === null ? { ...options, offset: offset ?? undefined, limit: limit ?? undefined } : options;
  }

  /** As answeredExactly in the library's filter.js: whether the rows sorted indexes return are exactly the matches. */
  function answeredExactly(plan) {
    const leaves = plan.kind === 'leaf' ? [plan] : plan.kind === 'and' && plan.items.every((i) => i.kind === 'leaf') ? plan.items : [];
    const nan = (l) => (Array.isArray(l.value) ? l.value : [l.value]).some((v) => typeof v === 'number' && Number.isNaN(v));
    if (!leaves.length || leaves.some((l) => !['eq', 'in', 'isNull', ...RANGE_OPS].includes(l.op) || !ORDERED_TYPES.has(l.column.type) || nan(l))) return false;
    return leaves.length === 1 || leaves.every((l) => RANGE_OPS.has(l.op) && l.column.position === leaves[0].column.position);
  }

  /** As setField in the library's schema.js: a column named `__proto__` becomes a field, not the prototype (#68). */
  function setField(target, name, value) {
    if (name === '__proto__') Object.defineProperty(target, name, { value, enumerable: true, writable: true, configurable: true });
    else target[name] = value;
  }

  /**
   * As columnCollector in the library's reader.js: one column's values for columnArrays(). add(column, from, to) takes
   * a decoded column's rows from..to-1 in one loop.
   */
  function columnCollector({ name, type }) {
    const PIECE = 8192; // values per piece: pieces are joined once, at the end
    const Typed = type === 'int' || type === 'float' || type === 'datetime' ? Float64Array : type === 'bool' ? Uint8Array : null;
    if (!Typed) {
      const values = [];
      return {
        add(column, from, to) {
          for (let r = from; r < to; r++) values.push(column[r]);
        },
        finish: () => ({ values }),
      };
    }
    const pieces = [];
    let piece = new Typed(PIECE);
    let used = 0;
    let count = 0;
    const nullRows = [];
    return {
      add(column, from, to) {
        for (let r = from; r < to; r++) {
          if (used === PIECE) {
            pieces.push(piece);
            piece = new Typed(PIECE);
            used = 0;
          }
          const v = column[r];
          if (v === null || v === undefined) {
            nullRows.push(count);
            piece[used] = Typed === Float64Array ? NaN : 0;
          } else if (type === 'datetime') piece[used] = typeof v === 'number' ? v : v.getTime();
          else if (type === 'bool') piece[used] = v ? 1 : 0;
          else if (typeof v === 'bigint') throw new JazminError(`Column '${name}' holds ${v}, beyond ±2^53: a Float64Array cannot hold it exactly (use find())`);
          else piece[used] = v;
          used++;
          count++;
        }
      },
      finish() {
        const values = new Typed(count);
        let at = 0;
        for (const p of pieces) {
          values.set(p, at);
          at += p.length;
        }
        values.set(piece.subarray(0, used), at);
        if (!nullRows.length) return { values };
        const nulls = new Uint8Array((count + 7) >> 3);
        for (const r of nullRows) nulls[r >> 3] |= 1 << (r & 7);
        return { values, nulls };
      },
    };
  }

  function planColumns(plan, into = new Set()) {
    if (!plan) return into;
    if (plan.kind === 'leaf' || plan.kind === 'nested') into.add(plan.column.position);
    else (plan.items ?? [plan.item]).forEach((n) => planColumns(n, into));
    return into;
  }

  /**
   * Nested column `column` with only the fields a plan's conditions on it read: the others are copies marked `unread`,
   * whose streams decoding passes over (as filterReads in the library's filter.js). The same definition when the
   * conditions read every field.
   */
  function filterReads(column, plan) {
    const innerOf = (nodes, position) => {
      const found = [];
      const walk = (n) => {
        if (n.kind === 'nested') {
          if (n.column.position === position) found.push(n.inner);
        } else if (n.kind === 'not') walk(n.item);
        else n.items?.forEach(walk);
      };
      nodes.forEach(walk);
      return found;
    };
    const reads = (nodes, position) => {
      const walk = (n) => (n.kind === 'leaf' || n.kind === 'nested' ? n.column.position === position : n.kind === 'not' ? walk(n.item) : (n.items?.some(walk) ?? false));
      return nodes.some(walk);
    };
    const fieldsRead = (part, nodes) => {
      if (part.type === 'list') {
        const item = part.item;
        const read = item.type === 'object' ? fieldsRead(item, nodes) : isNested(item.type) ? fieldsRead(item, innerOf(nodes, 0)) : item;
        return read === item ? part : { ...part, item: read };
      }
      let same = true;
      const fields = part.fields.map((f, i) => {
        const read = !reads(nodes, i) ? { ...f, unread: true } : isNested(f.type) ? fieldsRead(f, innerOf(nodes, i)) : f;
        if (read !== f) same = false;
        return read;
      });
      return same ? part : { ...part, fields };
    };
    return fieldsRead(column, innerOf([plan], column.position));
  }

  /** The type of the leaf at `path` (field positions; a list's item adds none) in a nested column, or null when none. */
  function leafType(column, path) {
    let node = column;
    for (const step of path) {
      while (node.type === 'list') node = node.item;
      if (node.type !== 'object' || !(Number.isInteger(step) && step >= 0 && step < node.fields.length)) return null;
      node = node.fields[step];
    }
    while (node.type === 'list') node = node.item;
    return isNested(node.type) ? null : node.type;
  }

  /**
   * Whether a nested condition may match in a chunk, from the statistics of the leaves its filter reads (spec 6.4):
   * `any` and `match` need an item or object that may match each condition; `all` may always match (an empty list does).
   */
  function nestedMayMatch(node, leafOf, path) {
    if (node.op === 'all') return true;
    const step = (position) => (node.part.type !== 'object' ? path : path === '' ? String(position) : `${path},${position}`);
    const partMayMatch = (n) => {
      switch (n.kind) {
        case 'and': return n.items.every(partMayMatch);
        case 'or': return n.items.some(partMayMatch);
        case 'not': return true;
        case 'nested': return nestedMayMatch(n, leafOf, step(n.column.position));
        default: {
          const stat = leafOf(step(n.column.position));
          return !stat || leafMayMatch(n, stat, stat.count);
        }
      }
    };
    return partMayMatch(node.inner);
  }

  function leafMayMatch(leaf, stat, rowCount) {
    if (!stat) return true;
    if (leaf.op === 'isNull') return leaf.value ? stat.nulls > 0 : stat.nulls < rowCount;
    if (stat.nulls === rowCount) return false;
    const { min, max } = stat;
    const cmp = (a, b) => keyCompare(leaf.column.type, a, b);
    const belowMax = (v, inclusive) => max === undefined || (inclusive ? cmp(v, max) <= 0 : cmp(v, max) < 0);
    const aboveMin = (v, inclusive) => min === undefined || (inclusive ? cmp(v, min) >= 0 : cmp(v, min) > 0);
    switch (leaf.op) {
      case 'eq': return aboveMin(leaf.value, true) && belowMax(leaf.value, true);
      case 'in': { // the first listed key at or above the minimum, if it is not above the maximum
        let lo = 0;
        let hi = leaf.sorted.length;
        if (min !== undefined) {
          while (lo < hi) {
            const mid = (lo + hi) >> 1;
            if (cmp(leaf.sorted[mid], min) < 0) lo = mid + 1;
            else hi = mid;
          }
        }
        return lo < leaf.sorted.length && belowMax(leaf.sorted[lo], true);
      }
      case 'gt': return max === undefined || cmp(max, leaf.value) > 0;
      case 'gte': return max === undefined || cmp(max, leaf.value) >= 0;
      case 'lt': return min === undefined || cmp(min, leaf.value) < 0;
      case 'lte': return min === undefined || cmp(min, leaf.value) <= 0;
      default: return true;
    }
  }

  /**
   * False when chunk statistics prove no row can match; `stats(col)` gives a column's statistics or undefined, and
   * `leaves(col, path)` a nested column's leaf's (path: field positions, as "1,0").
   */
  function mayMatch(node, stats, rowCount, leaves) {
    switch (node.kind) {
      case 'and': return node.items.every((n) => mayMatch(n, stats, rowCount, leaves));
      case 'or': return node.items.some((n) => mayMatch(n, stats, rowCount, leaves));
      case 'not': return true;
      case 'nested': {
        const stat = stats(node.column.position);
        if (stat && stat.nulls === rowCount) return false; // every list or object of the chunk is null: none matches
        return !leaves || nestedMayMatch(node, (path) => leaves(node.column.position, path), '');
      }
      default: return leafMayMatch(node, stats(node.column.position), rowCount);
    }
  }

  function leafMustMatch(leaf, stat, rowCount) {
    // Float statistics leave NaN values out, so they cannot prove that every row matches.
    if (!stat || leaf.column.type === 'float') return false;
    if (leaf.op === 'isNull') return leaf.value ? stat.nulls === rowCount : stat.nulls === 0;
    const { min, max } = stat;
    if (stat.nulls !== 0 || min === undefined || max === undefined) return false;
    const cmp = (a, b) => keyCompare(leaf.column.type, a, b);
    switch (leaf.op) {
      case 'eq': return cmp(min, leaf.value) === 0 && cmp(max, leaf.value) === 0;
      case 'ne': return cmp(max, leaf.value) < 0 || cmp(min, leaf.value) > 0;
      case 'in': return cmp(min, max) === 0 && leaf.set.has(keyHash(leaf.column.type, min));
      case 'gt': return cmp(min, leaf.value) > 0;
      case 'gte': return cmp(min, leaf.value) >= 0;
      case 'lt': return cmp(max, leaf.value) < 0;
      case 'lte': return cmp(max, leaf.value) <= 0;
      default: return false;
    }
  }

  /** True when chunk statistics prove that every row matches (an offset can then skip the chunk by its row count). */
  function mustMatch(node, stats, rowCount) {
    switch (node.kind) {
      case 'and': return node.items.every((n) => mustMatch(n, stats, rowCount));
      case 'or': return node.items.some((n) => mustMatch(n, stats, rowCount));
      case 'not': return !mayMatch(node.item, stats, rowCount);
      case 'nested': return false; // statistics bound values, not whether every list has a matching item
      default: return leafMustMatch(node, stats(node.column.position), rowCount);
    }
  }

  /** Bounds the top-level AND of a filter puts on one column: { low, lowInclusive, high, highInclusive } or null. */
  function sortBounds(plan, position) {
    const leaves = plan.kind === 'and' ? plan.items : [plan];
    let bounds = null;
    for (const leaf of leaves) {
      if (leaf.kind !== 'leaf' || leaf.column.position !== position || !['eq', ...RANGE_OPS].includes(leaf.op)) continue;
      if (typeof leaf.value === 'number' && Number.isNaN(leaf.value)) continue;
      const cmp = (a, b) => keyCompare(leaf.column.type, a, b);
      bounds ??= {};
      if (leaf.op !== 'lt' && leaf.op !== 'lte' && (bounds.low === undefined || cmp(leaf.value, bounds.low) > 0)) {
        Object.assign(bounds, { low: leaf.value, lowInclusive: leaf.op !== 'gt' });
      }
      if (leaf.op !== 'gt' && leaf.op !== 'gte' && (bounds.high === undefined || cmp(leaf.value, bounds.high) < 0)) {
        Object.assign(bounds, { high: leaf.value, highInclusive: leaf.op !== 'lt' });
      }
    }
    return bounds;
  }

  /*
   * Index lookups (as the library's indexes.js): { op: 'eq', value } | { op: 'in', values }
   * | { op: 'range', low, lowInclusive, high, highInclusive } | { op: 'prefix', text } | { op: 'nulls' }
   * | { op: 'contains', text, ci }. cost(lookup): bytes of index data still to read (nothing is read to answer),
   * null when the index cannot answer it; rows(lookup): the sorted row ids.
   */
  const unionAll = (lists) => [...new Set(lists.flat())].sort((a, b) => a - b);
  function intersectSorted(a, b) {
    const out = [];
    for (let i = 0, j = 0; i < a.length && j < b.length;) {
      if (a[i] === b[j]) {
        out.push(a[i]);
        i++;
        j++;
      } else if (a[i] < b[j]) i++;
      else j++;
    }
    return out;
  }

  /**
   * The keys of a sorted index page with encoding 1 (reader feature 'index-deltas', spec 8.1), read in order: an int or
   * datetime key as the difference from the previous key, a string key as the number of UTF-8 bytes it shares with the
   * previous key and the bytes after them. Keys of other types are as in encoding 0.
   */
  class PageKeys {
    constructor(type) {
      this.type = type;
      this.previous = undefined;
      this.bytes = new Uint8Array(64); // the previous string key's UTF-8 bytes
      this.length = 0;
    }

    read(r) {
      if (this.type === 'int' || this.type === 'datetime') {
        let key;
        if (this.previous === undefined) key = r.varInt();
        else {
          const step = r.numberVarUint();
          if (!(step >= 1)) throw new JazminFormatError('Index page keys are not ascending');
          if (typeof this.previous === 'number' && typeof step === 'number' && Number.isSafeInteger(this.previous + step)) key = this.previous + step;
          else {
            const big = BigInt(this.previous) + BigInt(step);
            key = big >= BigInt(Number.MIN_SAFE_INTEGER) && big <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(big) : big;
          }
        }
        if (this.type === 'datetime') msFromFile(key);
        else if (typeof key === 'bigint' && (key > 2n ** 63n - 1n || key < -(2n ** 63n))) throw new JazminFormatError('An index key is out of range');
        this.previous = key;
        return key;
      }
      if (this.type === 'string') {
        const shared = r.varUint();
        const rest = r.varUint();
        if (shared > this.length || rest > r.remaining) throw new JazminFormatError('Index page is truncated');
        const length = shared + rest;
        if (this.bytes.length < length) {
          const grown = new Uint8Array(Math.max(length, this.bytes.length * 2));
          grown.set(this.bytes.subarray(0, shared));
          this.bytes = grown;
        }
        this.bytes.set(r.bytes(rest), shared);
        this.length = length;
        return fromUtf8.decode(this.bytes.subarray(0, length));
      }
      return readKey(r, this.type);
    }
  }

  /** Postings of an entry in a page with encoding 1: the first row id is a zigzag difference from `previousFirst`. */
  function readRowIds(r, previousFirst) {
    const count = r.varUint();
    if (count < 1 || count > r.remaining) throw new JazminFormatError('Postings are truncated');
    const step = r.varInt();
    let previous = previousFirst + step;
    if (typeof step !== 'number' || !(previous >= 0) || previous > Number.MAX_SAFE_INTEGER) throw new JazminFormatError('A row id is out of range');
    const ids = new Array(count);
    ids[0] = previous;
    for (let i = 1; i < count; i++) {
      previous += r.varUint();
      if (previous > Number.MAX_SAFE_INTEGER) throw new JazminFormatError('A row id is out of range');
      ids[i] = previous;
    }
    return ids;
  }

  /** A sorted index (spec 8.1): its directory is read up front; pages as lookups need them (a few kept). */
  class PagedIndex {
    /** `deltas`: the file has reader feature 'index-deltas', so pages may use encoding 1. */
    constructor(directory, type, load, deltas = false) {
      this.deltas = deltas;
      this.type = type;
      // Every page has a first key: for text, no bytes are the empty text (in statistics they mean "no bound").
      this.pages = directory.pages.map((p) => ({ ...p, first: type === 'string' ? fromUtf8.decode(p.first) : decodeBound(type, p.first) }));
      if (this.pages.some((p) => p.first === undefined)) throw new JazminFormatError('Index page has no first key');
      this.nullsAt = directory.nulls;
      this.load = load;
      this.cache = new Map();
    }

    async page(i) {
      let page = this.cache.get(i);
      if (page) {
        this.cache.delete(i);
      } else {
        const r = new Reader(await this.load(`page/${i}`, this.pages[i]));
        const encoding = r.byte();
        const keys = this.deltas && encoding === 1 ? new PageKeys(this.type) : null;
        if (encoding !== 0 && !keys) throw new JazminFormatError('Index page uses an encoding this reader does not support');
        const count = r.varUint();
        if (count > r.remaining || count !== this.pages[i].count) throw new JazminFormatError('Index page does not match its directory');
        page = { keys: new Array(count), postings: new Array(count) };
        let previousFirst = 0;
        for (let k = 0; k < count; k++) {
          if (keys) {
            page.keys[k] = keys.read(r);
            page.postings[k] = readRowIds(r, previousFirst);
            previousFirst = page.postings[k][0];
          } else {
            page.keys[k] = readKey(r, this.type);
            page.postings[k] = readPostings(r);
          }
        }
        if (!r.eof) throw new JazminFormatError('Index page has trailing bytes');
        if (this.cache.size >= PAGES_CACHED) this.cache.delete(this.cache.keys().next().value);
      }
      this.cache.set(i, page);
      return page;
    }

    /** Last page whose first key is <= value, or -1. */
    pageFor(value) {
      let lo = 0;
      let hi = this.pages.length;
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        if (keyCompare(this.type, this.pages[mid].first, value) <= 0) lo = mid + 1;
        else hi = mid;
      }
      return lo - 1;
    }

    span(lookup) {
      const last = this.pages.length - 1;
      const isNaNKey = (v) => typeof v === 'number' && Number.isNaN(v);
      switch (lookup.op) {
        case 'eq': {
          if (isNaNKey(lookup.value)) return [0, -1];
          const i = this.pageFor(lookup.value);
          return [Math.max(i, 0), i];
        }
        case 'range':
          if (isNaNKey(lookup.low) || isNaNKey(lookup.high)) return [0, -1];
          return [lookup.low === undefined ? 0 : Math.max(this.pageFor(lookup.low), 0), lookup.high === undefined ? last : this.pageFor(lookup.high)];
        case 'prefix': {
          const from = Math.max(this.pageFor(lookup.text), 0);
          let to = from;
          while (to < last && this.pages[to + 1].first.startsWith(lookup.text)) to++;
          return [from, Math.min(to, last)];
        }
        default: return [0, -1];
      }
    }

    cost(lookup) {
      if (lookup.op === 'contains') return null;
      if (lookup.op === 'nulls') return this.nullsAt ? this.nullsAt.length : 0;
      const pages = new Set();
      const add = ([from, to]) => {
        for (let i = from; i <= to; i++) if (!this.cache.has(i)) pages.add(i);
      };
      if (lookup.op === 'in') for (const value of lookup.values) add(this.span({ op: 'eq', value }));
      else add(this.span(lookup));
      let bytes = 0;
      for (const i of pages) bytes += this.pages[i].length;
      return bytes;
    }

    /** First position in a page whose key is >= value (> value when strict). */
    bound(page, value, strict) {
      let lo = 0;
      let hi = page.keys.length;
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        const c = keyCompare(this.type, page.keys[mid], value);
        if (c < 0 || (strict && c === 0)) lo = mid + 1;
        else hi = mid;
      }
      return lo;
    }

    async rows(lookup) {
      switch (lookup.op) {
        case 'eq': case 'in': {
          const lists = [];
          for (const value of lookup.op === 'eq' ? [lookup.value] : lookup.values) {
            const [from, to] = this.span({ op: 'eq', value });
            if (to < from) continue;
            const page = await this.page(from);
            const i = this.bound(page, value, false);
            if (i < page.keys.length && keyCompare(this.type, page.keys[i], value) === 0) lists.push(page.postings[i]);
          }
          return unionAll(lists);
        }
        case 'nulls': return this.nullsAt ? readPostingsSection(await this.load('nulls', this.nullsAt), 'Index null postings') : [];
        case 'range': case 'prefix': {
          const [from, to] = this.span(lookup);
          const lists = [];
          for (let j = from; j <= to; j++) {
            const page = await this.page(j);
            let start;
            let end;
            if (lookup.op === 'prefix') {
              start = this.bound(page, lookup.text, false);
              end = start;
              while (end < page.keys.length && page.keys[end].startsWith(lookup.text)) end++;
            } else {
              start = lookup.low === undefined ? 0 : this.bound(page, lookup.low, !lookup.lowInclusive);
              end = lookup.high === undefined ? page.keys.length : this.bound(page, lookup.high, lookup.highInclusive);
            }
            for (let k = start; k < end; k++) lists.push(page.postings[k]);
          }
          return unionAll(lists);
        }
        default: return [];
      }
    }
  }

  /** Whether a trigram index can narrow a search: not under 3 characters, nor case-insensitive non-ASCII. */
  function trigramsOf(text) {
    const lower = text.replace(/[A-Z]/g, (c) => String.fromCharCode(c.charCodeAt(0) + 32));
    const grams = new Set();
    for (let i = 0; i + 3 <= lower.length; i++) grams.add(lower.substring(i, i + 3));
    return grams;
  }
  const trigramAnswers = (text, ci) => !(ci && /[^\x00-\x7f]/.test(text)) && trigramsOf(text).size > 0;

  /** Steps over postings without making the row ids, eight bytes at a time (as the library's skipPostings). */
  function skipPostings(r) {
    const count = r.varUint();
    if (count > r.remaining) throw new JazminFormatError('Postings are truncated');
    const { buf, view } = r;
    let pos = r.pos;
    let left = count;
    // A window of 8 bytes ends at most 8 varints (bytes with the high bit clear): while 8 are left, step over it whole.
    for (const end = buf.length - 8; left >= 8 && pos <= end; pos += 8) {
      const low = (view.getUint32(pos, true) & 0x80808080) >>> 7;
      const high = (view.getUint32(pos + 4, true) & 0x80808080) >>> 7;
      left -= 8 - (Math.imul(low, 0x01010101) >>> 24) - (Math.imul(high, 0x01010101) >>> 24);
    }
    for (; left > 0; pos++) {
      if (pos >= buf.length) throw new JazminFormatError('Postings are truncated');
      if ((buf[pos] & 0x80) === 0) left--;
    }
    r.pos = pos;
  }

  /** Postings intersected with the sorted row ids `ids` (kept in place in `ids`) as they are read: no list is made. */
  function intersectPostings(r, ids) {
    const count = r.varUint();
    if (count > r.remaining) throw new JazminFormatError('Postings are truncated');
    let kept = 0;
    let j = 0;
    let previous = 0;
    for (let i = 0; i < count && j < ids.length; i++) {
      previous += r.varUint();
      if (previous > Number.MAX_SAFE_INTEGER) throw new JazminFormatError('A row id is out of range');
      while (j < ids.length && ids[j] < previous) j++;
      if (ids[j] === previous) ids[kept++] = ids[j++];
    }
    ids.length = kept;
    return ids;
  }

  const GRAM_HIGH = 4294967296; // a gram (c0, c1, c2) is held as c0·2³² + c1·2¹⁶ + c2: numeric order is code-unit order

  /**
   * One segment of a trigram index (spec 8.2), as the library's TrigramIndex: where each gram's postings are, in two
   * typed arrays. Row ids are made only for the grams a lookup uses.
   */
  class TrigramSegment {
    constructor(bytes) {
      const r = new Reader(bytes);
      if (r.byte() !== 0) throw new JazminFormatError('Trigram index uses an encoding this reader does not support');
      const count = r.varUint();
      if (count > r.remaining / 7) throw new JazminFormatError('Trigram index is truncated');
      let grams = new Float64Array(count);
      let offsets = bytes.length > 0xffffffff ? new Float64Array(count) : new Uint32Array(count);
      let ascending = true;
      for (let i = 0; i < count; i++) {
        const c0 = r.u16();
        const c1 = r.u16();
        const gram = c0 * GRAM_HIGH + c1 * 65536 + r.u16();
        if (i > 0 && gram <= grams[i - 1]) ascending = false;
        grams[i] = gram;
        offsets[i] = r.pos;
        skipPostings(r);
      }
      if (!r.eof) throw new JazminFormatError('Trigram index has trailing bytes');
      if (!ascending) {
        // Spec 8.2 orders the grams; an index that does not is still read.
        const order = Array.from({ length: count }, (_, i) => i).sort((x, y) => grams[x] - grams[y]);
        grams = Float64Array.from(order, (i) => grams[i]);
        offsets = offsets.constructor.from(order, (i) => offsets[i]);
      }
      this.bytes = bytes;
      this.grams = grams;
      this.offsets = offsets;
    }

    /** Where a gram's postings start, or -1 when no row has it. */
    find(gram) {
      let lo = 0;
      let hi = this.grams.length - 1;
      while (lo <= hi) {
        const mid = (lo + hi) >>> 1;
        if (this.grams[mid] < gram) lo = mid + 1;
        else if (this.grams[mid] > gram) hi = mid - 1;
        else return this.offsets[mid];
      }
      return -1;
    }

    /** The postings of each gram of `text`, rarest first, as { at, count }; or null when a gram is in no row. */
    lists(text) {
      const lists = [];
      for (const gram of trigramsOf(text)) {
        const at = this.find(gram.charCodeAt(0) * GRAM_HIGH + gram.charCodeAt(1) * 65536 + gram.charCodeAt(2));
        if (at < 0) return null;
        lists.push({ at, count: new Reader(this.bytes, at).varUint() });
      }
      return lists.sort((x, y) => x.count - y.count);
    }

    /** At most how many rows rows() returns: those of the text's rarest gram. */
    bound(lookup) {
      const lists = this.lists(lookup.text);
      return lists === null ? 0 : lists.length ? lists[0].count : Infinity;
    }

    /** How far apart the rows of the text's rarest gram are: from its first row id to its last, inclusive. */
    span(lookup) {
      const lists = this.lists(lookup.text);
      if (lists === null) return 0;
      if (!lists.length) return Infinity;
      const r = new Reader(this.bytes, lists[0].at);
      const count = r.varUint();
      let first = 0;
      let last = 0;
      for (let i = 0; i < count; i++) {
        last += r.varUint();
        if (last > Number.MAX_SAFE_INTEGER) throw new JazminFormatError('A row id is out of range');
        if (i === 0) first = last;
      }
      return count ? last - first + 1 : 0;
    }

    /** Superset of the rows that may contain the text, from its rarest gram; the others intersected as read. */
    rows(lookup) {
      const lists = this.lists(lookup.text);
      if (!lists?.length) return [];
      let result = readPostings(new Reader(this.bytes, lists[0].at));
      for (let i = 1; i < lists.length && result.length; i++) result = intersectPostings(new Reader(this.bytes, lists[i].at), result);
      return result;
    }
  }

  const COMMON_SHARE = 1 / 4; // see LazyTrigramIndex.rows

  /** A trigram index, read only when a lookup is made: until then a lookup costs its whole size. */
  class LazyTrigramIndex {
    constructor(bytes, load) {
      this.bytes = bytes;
      this.load = load;
      this.segments = null;
    }

    cost(lookup) {
      if (lookup.op !== 'contains' || !trigramAnswers(lookup.text, lookup.ci)) return null;
      return this.segments ? 0 : this.bytes;
    }

    /**
     * Row ids that may match; or null, given `scanRows` (the rows a scan would read), when the text is common (as the
     * library's LazyTrigramIndex.rows): its rarest gram is in over a quarter of them, spread over three quarters.
     */
    async rows(lookup, scanRows) {
      this.segments ??= (await this.load()).map((bytes) => new TrigramSegment(bytes));
      const sum = (measure) => this.segments.reduce((n, segment) => n + segment[measure](lookup), 0);
      if (scanRows !== undefined && sum('bound') > scanRows * COMMON_SHARE && sum('span') > scanRows * (1 - COMMON_SHARE)) return null;
      // Segments hold different rows: each one's candidates are found apart, then united.
      const lists = this.segments.map((segment) => segment.rows(lookup));
      return lists.length === 1 ? lists[0] : unionAll(lists);
    }
  }

  /** Several index segments of one column (the original rows, and each append's): costs add up, rows unite. */
  class CompositeIndex {
    constructor(parts) {
      this.parts = parts;
    }

    cost(lookup) {
      let bytes = 0;
      for (const part of this.parts) {
        const c = part.cost(lookup);
        if (c === null) return null;
        bytes += c;
      }
      return bytes;
    }

    async rows(lookup) {
      const lists = [];
      for (const part of this.parts) lists.push(await part.rows(lookup));
      return unionAll(lists);
    }
  }

  /** The index lookup a condition can use - [kind, lookup] - or null. */
  function leafLookup(leaf) {
    switch (leaf.op) {
      case 'contains': case 'icontains': return ['trigram', { op: 'contains', text: leaf.value, ci: leaf.op === 'icontains' }];
      case 'eq': return ['sorted', { op: 'eq', value: leaf.value }];
      case 'in': return ['sorted', { op: 'in', values: leaf.value }];
      case 'startsWith': return ['sorted', { op: 'prefix', text: leaf.value }];
      case 'isNull': return leaf.value ? ['sorted', { op: 'nulls' }] : null;
      case 'gt': case 'gte': return ['sorted', { op: 'range', low: leaf.value, lowInclusive: leaf.op === 'gte' }];
      case 'lt': case 'lte': return ['sorted', { op: 'range', high: leaf.value, highInclusive: leaf.op === 'lte' }];
      default: return null;
    }
  }

  /**
   * How indexes can narrow a filter: { cost, rows() } or null (as the library's indexPlan). Range conditions on one
   * column (in an AND) become one bounded lookup; lookups are taken cheapest first within `budget` bytes. Given
   * `scanRows`, a text search for common text narrows nothing, and rows() may then return null: scan.
   */
  async function indexPlan(node, indexes, budget, scanRows) {
    const lookupPlan = async (leaf, kind, lookup) => {
      const index = await indexes(leaf.column.name, kind);
      const cost = index ? index.cost(lookup) : null;
      return cost === null || cost > budget ? null : { cost, rows: () => index.rows(lookup, scanRows) };
    };
    switch (node.kind) {
      case 'and': {
        const parts = [];
        const ranges = new Map(); // column position -> [leaf, merged range lookup]
        for (const item of node.items) {
          if (item.kind === 'leaf' && RANGE_OPS.has(item.op) && !(typeof item.value === 'number' && Number.isNaN(item.value))) {
            const [, add] = leafLookup(item);
            const [, merged] = ranges.get(item.column.position) ?? [item, { op: 'range' }];
            const cmp = (a, b) => keyCompare(item.column.type, a, b);
            if (add.low !== undefined && (merged.low === undefined || cmp(add.low, merged.low) > 0 || (cmp(add.low, merged.low) === 0 && !add.lowInclusive))) {
              Object.assign(merged, { low: add.low, lowInclusive: add.lowInclusive });
            }
            if (add.high !== undefined && (merged.high === undefined || cmp(add.high, merged.high) < 0 || (cmp(add.high, merged.high) === 0 && !add.highInclusive))) {
              Object.assign(merged, { high: add.high, highInclusive: add.highInclusive });
            }
            ranges.set(item.column.position, [item, merged]);
          } else {
            parts.push(await indexPlan(item, indexes, budget, scanRows));
          }
        }
        for (const [leaf, lookup] of ranges.values()) parts.push(await lookupPlan(leaf, 'sorted', lookup));
        const usable = parts.filter(Boolean).sort((a, b) => a.cost - b.cost);
        const chosen = [];
        let cost = 0;
        for (const part of usable) {
          if (cost + part.cost > budget) break;
          chosen.push(part);
          cost += part.cost;
        }
        if (!chosen.length) return null;
        return {
          cost,
          rows: async () => {
            let result = null;
            for (let i = 0; i < chosen.length && result?.length !== 0; i++) {
              const rows = await chosen[i].rows();
              if (rows !== null) result = result === null ? rows : intersectSorted(result, rows);
            }
            return result;
          },
        };
      }
      case 'or': {
        const parts = [];
        let cost = 0;
        for (const item of node.items) {
          const part = await indexPlan(item, indexes, budget, scanRows);
          if (part === null) return null;
          parts.push(part);
          cost += part.cost;
        }
        const rows = async () => {
          const lists = await Promise.all(parts.map((p) => p.rows()));
          return lists.includes(null) ? null : unionAll(lists);
        };
        return cost > budget ? null : { cost, rows };
      }
      case 'not': case 'nested': return null;
      default: {
        const lookup = leafLookup(node);
        return lookup ? lookupPlan(node, lookup[0], lookup[1]) : null;
      }
    }
  }

  // ---- sources: a File / Blob read in slices, or bytes in memory -------------------------------------

  const FILE_CHANGED = new Set(['NotReadableError', 'NotFoundError']);

  function sourceOf(input) {
    if (input instanceof Uint8Array) {
      return { size: input.length, read: async (offset, length) => input.subarray(offset, offset + length) };
    }
    if (input instanceof ArrayBuffer) return sourceOf(new Uint8Array(input));
    if (typeof Blob !== 'undefined' && input instanceof Blob) {
      // A File whose disk content can't be read fails with a DOMException (File API: NotReadableError, NotFoundError);
      // a Blob made in memory always reads. Other errors (out of memory) are passed on as they are.
      return {
        size: input.size,
        read: async (offset, length) => {
          try {
            return new Uint8Array(await input.slice(offset, offset + length).arrayBuffer());
          } catch (error) {
            throw typeof DOMException !== 'undefined' && error instanceof DOMException ? new JazminFileChangedError(error) : error;
          }
        },
      };
    }
    // Any other source: { size, read(offset, length) -> Uint8Array or a promise of one }.
    if (input && Number.isSafeInteger(input.size) && input.size >= 0 && typeof input.read === 'function') {
      return {
        size: input.size,
        read: async (offset, length) => {
          let bytes;
          try {
            bytes = await input.read(offset, length);
          } catch (error) {
            // What browsers throw when a File changed (NotReadableError) or is gone (NotFoundError): a source that
            // reads a File gets the same error as the File itself.
            throw FILE_CHANGED.has(error?.name) && !(error instanceof JazminError) ? new JazminFileChangedError(error) : error;
          }
          if (!(bytes instanceof Uint8Array) || bytes.length !== length) throw new JazminFormatError('The source returned the wrong number of bytes');
          return bytes;
        },
      };
    }
    throw new JazminError('Open a File, Blob, ArrayBuffer, Uint8Array or { size, read(offset, length) }');
  }

  const BLOCK_SIZE = 64 * 1024; // bytes fetched per range request, at least
  const BLOCKS_CACHED = 64; // fetched blocks kept per file (4 MiB with the default block size)

  /**
   * A file on a web server read with HTTP range requests. The first request fetches the last block (the trailer,
   * header and directories of most files, and the size from Content-Range); later reads fetch whole aligned blocks,
   * kept in a small cache, and reads of the same block wait for one request. A server that answers with the whole
   * file instead (no range support) is read from memory. Cross-origin servers must expose Content-Range (CORS).
   */
  async function urlSource(url, { headers = {}, blockSize = BLOCK_SIZE } = {}) {
    if (!(Number.isSafeInteger(blockSize) && blockSize >= 1024)) throw new JazminError('blockSize must be at least 1024 bytes');
    const get = async (range) => {
      let response;
      try {
        response = await fetch(url, { headers: { ...headers, Range: range } });
      } catch (error) {
        throw new JazminError(`Could not read ${url}: ${error.message}`);
      }
      if (response.status !== 206 && response.status !== 200) throw new JazminError(`Could not read ${url}: HTTP ${response.status}`);
      return response;
    };
    const tail = await get(`bytes=-${blockSize}`);
    const body = new Uint8Array(await tail.arrayBuffer());
    if (tail.status === 200) return sourceOf(body); // no range support: the whole file came back
    const total = /\/(\d+)\s*$/.exec(tail.headers.get('Content-Range') ?? '');
    if (!total) throw new JazminError(`${url}: the server's answer has no readable Content-Range header (cross-origin servers must expose it)`);
    const size = Number(total[1]);
    const blocks = new Map(); // block number -> bytes (least recently used first), or a pending fetch
    const keep = (n, bytes) => {
      blocks.delete(n);
      blocks.set(n, bytes);
      if (blocks.size > BLOCKS_CACHED) blocks.delete(blocks.keys().next().value);
    };
    // The tail block: the bytes it holds, cut at block boundaries (its start need not be one).
    const tailStart = size - body.length;
    for (let n = Math.ceil(tailStart / blockSize); n * blockSize < size; n++) {
      const start = n * blockSize - tailStart;
      keep(n, body.subarray(start, Math.min(start + blockSize, body.length)));
    }
    const fetchBlocks = async (first, last) => {
      const start = first * blockSize;
      const end = Math.min((last + 1) * blockSize, size) - 1;
      const response = await get(`bytes=${start}-${end}`);
      const bytes = new Uint8Array(await response.arrayBuffer());
      const from = response.status === 200 ? start : 0; // a server may answer a range with the whole file
      if (bytes.length < from + end - start + 1) throw new JazminFormatError(`${url}: the server returned fewer bytes than asked for`);
      for (let n = first; n <= last; n++) keep(n, bytes.subarray(from + (n - first) * blockSize, from + Math.min((n - first + 1) * blockSize, end - start + 1)));
    };
    return {
      size,
      async read(offset, length) {
        const first = Math.floor(offset / blockSize);
        const last = Math.floor((offset + Math.max(length, 1) - 1) / blockSize);
        if (last - first + 1 > BLOCKS_CACHED / 2) {
          // A large read (a big index, say) would push its own blocks out of the cache: fetch it as it is.
          const response = await get(`bytes=${offset}-${offset + length - 1}`);
          const bytes = new Uint8Array(await response.arrayBuffer());
          const from = response.status === 200 ? offset : 0;
          if (bytes.length < from + length) throw new JazminFormatError(`${url}: the server returned fewer bytes than asked for`);
          return bytes.subarray(from, from + length);
        }
        // One request for the blocks still missing (from the first missing to the last), shared by concurrent reads.
        let missingFrom = -1;
        let missingTo = -1;
        for (let n = first; n <= last; n++) {
          if (!blocks.has(n)) {
            if (missingFrom < 0) missingFrom = n;
            missingTo = n;
          }
        }
        if (missingFrom >= 0) {
          const pending = fetchBlocks(missingFrom, missingTo);
          const waiting = [];
          for (let n = missingFrom; n <= missingTo; n++) {
            if (!blocks.has(n)) {
              blocks.set(n, pending);
              waiting.push(n);
            }
          }
          try {
            await pending;
          } catch (error) {
            for (const n of waiting) if (blocks.get(n) === pending) blocks.delete(n); // a later read tries again
            throw error;
          }
        }
        for (let n = first; n <= last; n++) if (blocks.get(n) instanceof Promise) await blocks.get(n);
        const out = new Uint8Array(length);
        for (let n = first; n <= last; n++) {
          const block = blocks.get(n);
          keep(n, block);
          const blockStart = n * blockSize;
          const from = Math.max(offset, blockStart);
          const to = Math.min(offset + length, blockStart + block.length);
          out.set(block.subarray(from - blockStart, to - blockStart), from - offset);
        }
        return out;
      },
    };
  }

  /**
   * Opens a JAZMIN file on a web server, reading only the parts a query needs (HTTP range requests). options: those
   * of open(), plus { headers } (sent with every request, e.g. Authorization) and { blockSize } (bytes per request,
   * at least; default 64 KiB).
   */
  async function openUrl(url, options = {}) {
    const { headers, blockSize, ...openOptions } = options;
    return open(await urlSource(url, { headers, blockSize }), openOptions);
  }

  /**
   * Opens a JAZMIN file made into a script (the library's portableScript(), or "jazmin script"), at `url`: relative to
   * the page, or a file:/// address. Pages opened from disk can't read a file beside them, but they can load a script,
   * from any folder. The script registers the file under its own address (globalThis.JazminScripts); one the page
   * already loaded with a <script> element is used as it is. The page holds the whole file in memory: for small files.
   * options: those of open().
   */
  async function openScript(url, options = {}) {
    return open(await scriptBytes(url), options);
  }

  /**
   * The bytes of a JAZMIN file made into a script, loaded as openScript() loads it: for example to hand the file to the
   * viewer in an iframe (postMessage({ type: 'jazmin:open', file: new Blob([bytes]), name })). Still encrypted.
   */
  async function scriptBytes(url) {
    if (typeof document === 'undefined') throw new JazminError('openScript() loads a script into a page; elsewhere, open the .jzm with open()');
    const scripts = (global.JazminScripts = global.JazminScripts || {});
    const src = new URL(url, document.baseURI).href;
    // Taken as the script's load event fires, right after it ran: another load of the same script can't mix in.
    const take = () => {
      const entry = scripts[src];
      delete scripts[src]; // the text can go: the reader keeps the bytes
      return entry;
    };
    const entry = scripts[src] ? take() : await new Promise((resolve, reject) => {
      const script = document.createElement('script');
      script.onload = () => {
        script.remove();
        resolve(take());
      };
      script.onerror = () => {
        script.remove();
        reject(new JazminError(`Could not load ${url}`));
      };
      script.src = src;
      document.head.append(script);
    });
    if (!entry || typeof entry.data !== 'string') throw new JazminFormatError(`${url} is not a JAZMIN file made into a script (portableScript, or "jazmin script")`);
    return typeof Uint8Array.fromBase64 === 'function' ? Uint8Array.fromBase64(entry.data) : base64ToBytes(entry.data);
  }

  // ---- the reader ---------------------------------------------------------------------------------

  /**
   * Opens a JAZMIN file. `input`: a File, Blob, ArrayBuffer or Uint8Array. options: { key } (jzk1-... master or owner
   * key, or jza1-... access key), { password }, { unlockToken } for online access keys, { table } (default: the first).
   */
  async function open(input, options = {}) {
    const file = await openFile(sourceOf(input), options);
    return file.table(options.table);
  }

  /** What is shared by the readers of a file's tables: source, header, keys, files. */
  async function openFile(source, options) {
    const { size } = source;
    const read = async (offset, length) => {
      if (!(offset >= 0 && length >= 0 && offset + length <= size)) throw new JazminFormatError('Unexpected end of file');
      return source.read(offset, length);
    };
    if (size < PREAMBLE + TRAILER) throw new JazminFormatError('File is too small to be JAZMIN');
    const preamble = await read(0, PREAMBLE);
    const magic = fromUtf8.decode(preamble.subarray(0, 4));
    if (magic === 'JZMN') throw new JazminFormatError('This file uses a pre-release JAZMIN draft format - write it again from its source data');
    if (magic !== 'JZM1') throw new JazminFormatError('Not a JAZMIN file');
    const pv = view(preamble);
    const flags = pv.getUint16(4, true);
    if (flags & ~KNOWN_FLAGS) throw new JazminFormatError(`Unsupported file features (flags 0x${flags.toString(16)})`);
    const fileId = preamble.slice(8, 24);
    const salt = preamble.slice(24, 56);
    const iterations = pv.getUint32(56, true);
    const trailer = await locateTrailer(read, size);

    /**
     * Reads, checks (digest, CRC-32), decrypts and decompresses a section. `bytes`: the section as stored, when
     * readSections() has read it already.
     */
    async function section(ref, sectionId, key, { requireDigest = false, bytes = null } = {}) {
      if (!(ref.length >= ENVELOPE)) throw new JazminFormatError(`Section '${sectionId}' is truncated`);
      const s = bytes ?? await read(ref.offset, ref.length);
      if (file.cost) file.cost.bytesRead += ref.length;
      if (ref.digest) {
        if (!equal(await sha256(s), ref.digest)) throw new JazminFormatError(`Section '${sectionId}' does not match the owner's signature`);
      } else if (requireDigest) {
        throw new JazminFormatError(`Section '${sectionId}' has no digest`);
      }
      return decode(s, sectionId, key);
    }

    /**
     * Many sections as stored, by the position of their ref (null for a ref read on its own later): neighbours less
     * than MERGE_GAP apart are read together, up to MERGE_SPAN bytes at a time. A browser answers each read of a File
     * or Blob on another process (about half a millisecond each in Chrome, however small), so a key spanning
     * thousands of partitions reads their directories in a few reads instead of thousands (issue #258).
     */
    async function readSections(refs) {
      const out = new Array(refs.length).fill(null);
      const order = refs.map((ref, k) => k).filter((k) => refs[k]?.length >= ENVELOPE).sort((a, b) => refs[a].offset - refs[b].offset);
      const spans = [];
      for (const k of order) {
        const { offset, length } = refs[k];
        const last = spans.at(-1);
        if (last && offset >= last.start && offset - last.end <= MERGE_GAP && offset + length - last.start <= MERGE_SPAN) {
          last.end = Math.max(last.end, offset + length);
          last.members.push(k);
        } else spans.push({ start: offset, end: offset + length, members: [k] });
      }
      await Promise.all(spans.filter((span) => span.members.length > 1).map(async (span) => {
        const bytes = await read(span.start, span.end - span.start);
        for (const k of span.members) out[k] = bytes.subarray(refs[k].offset - span.start, refs[k].offset - span.start + refs[k].length);
      }));
      return out;
    }

    async function decode(s, sectionId, key) {
      if (s.length < ENVELOPE) throw new JazminFormatError(`Section '${sectionId}' is truncated`);
      const v = view(s);
      const codec = s[0];
      const encrypted = (s[1] & 1) !== 0;
      const rawLength = v.getUint32(4, true);
      const payloadLength = v.getUint32(8, true);
      let body = s.subarray(ENVELOPE, ENVELOPE + payloadLength);
      if (body.length !== payloadLength || payloadLength + ENVELOPE !== s.length) throw new JazminFormatError(`Section '${sectionId}' is truncated`);
      if (crc32(body) !== v.getUint32(12, true)) throw new JazminFormatError(`Section '${sectionId}' failed its CRC-32 check`);
      if (key && !encrypted) throw new JazminFormatError(`Section '${sectionId}' is not encrypted but the file is`);
      if (encrypted) {
        // All the sections of a file with no key are stored as they are: there the flag is damage (spec 11).
        if (!key && !(flags & (FLAG_ENCRYPTED | FLAG_ACCESS))) throw new JazminFormatError(`Section '${sectionId}' is marked as encrypted but the file is not`);
        if (!key) throw new JazminKeyError('This file is encrypted - enter its key or password');
        body = await decrypt(key, body, concat(fileId, s.subarray(0, 8), utf8.encode(sectionId)));
      }
      if (codec === CODEC_DEFLATE) return inflateRaw(body, rawLength);
      if (codec === CODEC_BROTLI) throw new JazminFormatError('Brotli sections cannot be read in browsers - write the file with deflate');
      if (codec !== CODEC_NONE) throw new JazminFormatError(`Unsupported codec ${codec}`);
      if (body.length !== rawLength) throw new JazminFormatError(`Section '${sectionId}' has the wrong decompressed length`);
      return body;
    }

    const plainSection = (bytes, sectionId) => {
      if (bytes.length < ENVELOPE || bytes[0] !== CODEC_NONE || bytes[1] !== 0) throw new JazminFormatError(`Section '${sectionId}' must be stored as is`);
      return decode(bytes, sectionId, null);
    };

    const headerSection = await read(trailer.header.offset, trailer.header.length);
    let headerRaw;
    let keys = null; // key or password files: { master }
    let access = null; // access-controlled files
    if (flags & FLAG_ACCESS) {
      if (options.password || !options.key) throw new JazminKeyError('This file is access-controlled - enter an owner key or access key');
      const key = await parseKey(options.key);
      if (key.kind === 'owner') throw Object.assign(new JazminKeyError(MASTER_KEY_REFUSED), { masterKeyRefused: true });
      if (!trailer.keySlots.length || !trailer.signature.length) throw new JazminFormatError('Key-slot or signature section is missing');
      const slotsSection = await read(trailer.keySlots.offset, trailer.keySlots.length);
      const signature = await plainSection(await read(trailer.signature.offset, trailer.signature.length), 'signature');
      if (signature.length !== 65 + 64) throw new JazminFormatError('Signature section has the wrong length');
      const owner = signature.subarray(0, 65);
      if (!equal((await sha256(owner)).subarray(0, 8), key.fingerprint)) throw new JazminKeyError('This file was not signed by the owner of this key');
      const message = concat(utf8.encode('JAZMIN/1/signature'), fileId, await sha256(slotsSection), await sha256(headerSection));
      if (!(await verifySignature(owner, message, signature.subarray(65)))) throw new JazminFormatError("The file's owner signature is invalid - the file was modified");
      const secret = key.secret;
      const id = await slotId(secret);
      const list = await plainSection(slotsSection, 'keyslots');
      const page = findPage(list, id);
      if (!page) throw new JazminKeyError('This key has not been granted access to this file');
      const pageSection = await read(page.offset, page.length);
      if (!equal(await sha256(pageSection), page.digest)) throw new JazminFormatError("Key-slot page does not match the owner's signature");
      const slot = findSlot(await plainSection(pageSection, `keyslots/${page.index}`), id);
      if (!slot) throw new JazminKeyError('This key has not been granted access to this file');
      let share = null;
      if (slot.online) {
        if (!options.unlockToken) throw new JazminUnlockRequiredError("This key needs an unlock token from the file owner's key service", toHex(fileId), toHex(id));
        share = await parseUnlockToken(options.unlockToken);
      }
      let bundle;
      try {
        const kek = await hkdf(share ? concat(secret, share) : secret, salt, 'JAZMIN/1/slot');
        bundle = parseJson(fromUtf8.decode(await decrypt(kek, slot.sealed, concat(fileId, id))), 'A key slot', true);
      } catch (error) {
        if (slot.online && error instanceof JazminKeyError) throw new JazminKeyError('The unlock token is not valid for this key and file');
        throw error;
      }
      const isOwner = bundle.owner !== undefined;
      const b = (s) => base64ToBytes(String(s));
      access = {
        isOwner,
        keyId: toHex(id), // the access key's id, as the owner's grants list it
        header: b(bundle.header),
        owner: isOwner ? b(bundle.owner) : null,
        partitions: new Map(Object.entries(bundle.partitions ?? {}).map(([pid, s]) => [pid, b(s)])),
        columns: new Map(Object.entries(bundle.columns ?? {}).map(([g, s]) => [g, b(s)])),
        files: new Map(Object.entries(bundle.files ?? {}).map(([g, s]) => [g, b(s)])),
        expires: bundle.expires,
        online: Boolean(bundle.online),
        // The key of what this key's holder sends back to the owner (spec 7.8); files written before it have none.
        submission: typeof bundle.submission === 'string' ? await keyText(b(bundle.submission)) : null,
        masks: readBundleMasks(bundle.masks),
        editLimit: bundle.edit, // what this key may send back (spec 7.9.1), as written
      };
      if (access.expires !== undefined) {
        const expires = Date.parse(access.expires);
        // The libraries also keep a last-seen record; a browser cannot keep one users could not clear.
        if (!(Date.now() <= expires)) throw new JazminKeyError(`Access for this key expired at ${access.expires}`);
      }
      headerRaw = await decode(headerSection, 'header', await hkdf(access.header, salt, 'JAZMIN/1/header'));
    } else {
      if (options.key && /^\s*jza1-/.test(options.key)) throw new JazminKeyError('This file is not access-controlled - use its master key');
      if (flags & FLAG_ENCRYPTED) {
        if (!options.key && !options.password) throw new JazminKeyError('This file is encrypted - enter its key or password');
        if (options.password && !(flags & FLAG_PASSWORD)) throw new JazminKeyError('This file was encrypted with a key, not a password');
        let master;
        if (options.password) {
          if (!(iterations >= MIN_KDF_ITERATIONS && iterations <= MAX_KDF_ITERATIONS)) throw new JazminFormatError(`The file asks for ${iterations} password iterations`);
          master = await pbkdf2(options.password, salt, iterations);
        } else {
          const key = await parseKey(options.key);
          if (key.kind !== 'owner') throw new JazminKeyError('This file needs its master key (jzk1-...)');
          master = key.bytes;
        }
        keys = { master };
        headerRaw = await decode(headerSection, 'header', await hkdf(master, salt, 'JAZMIN/1/header'));
      } else {
        if (options.key || options.password) throw new JazminKeyError('A key was entered but the file is not encrypted');
        headerRaw = await decode(headerSection, 'header', null);
      }
    }
    const header = readHeader(headerRaw);
    if (access?.expires !== undefined && Date.now() + 5 * 60000 < (header.modified || header.created)) {
      throw new JazminKeyError('The clock reads earlier than when this file was written - access refused'); // spec 7.7, check 2
    }
    const unsupported = header.readerFeatures.filter((feature) => feature !== 'index-deltas' && feature !== NESTED_COLUMNS);
    if (unsupported.length) throw new JazminFormatError(`This file needs features this reader does not support: ${unsupported.join(', ')}`);
    if (!header.tables.length) throw new JazminFormatError('Catalog: the file lists no tables');

    const file = {
      header, fileId, salt, size, keys, access, section, read, readSections,
      trailer, flags, iterations, // for verify()
      cost: null, // while explain({ analyze }) runs a query: what it reads
      gate: limiter(PARALLEL_SECTIONS), // file.gate(fn): fn() once fewer than PARALLEL_SECTIONS sections are being read
      metadata: header.metadata ? parseJson(header.metadata, 'Metadata', true) : {},
      /** Key of a catalog section: keyring group (key files) or HKDF(secret) (access-controlled files). */
      async key(sectionId, secret, group = 'data') {
        if (access) return hkdf(secret, salt, `JAZMIN/1/${sectionId}`);
        if (!keys) return null;
        const ring = header.keyring[group];
        if (!ring) throw new JazminFormatError(`Keyring has no secret for group '${group}'`);
        return hkdf(keys.master, ring, `JAZMIN/1/${sectionId}`);
      },
      async partitionSecret(id) {
        return access.isOwner ? hkdf(access.owner, salt, `JAZMIN/1/partition/${id}`) : access.partitions.get(id) ?? null;
      },
      async columnSecret(group) {
        return access.isOwner ? hkdf(access.owner, salt, `JAZMIN/1/column-group/${group}`) : access.columns.get(group) ?? null;
      },
      table: (name) => openTable(file, name, true),
      // The table readers handed out (weakly held): unlocking a masked column builds them again (spec 7.6.8).
      readers: new Set(),
    };
    return file;
  }

  async function locateTrailer(read, size) {
    const parse = (t, end) => {
      const v = view(t);
      return {
        end, // where this version ends: the file's size, unless an append was cut short
        header: { offset: Number(v.getBigUint64(0, true)), length: v.getUint32(8, true) },
        keySlots: { offset: Number(v.getBigUint64(12, true)), length: v.getUint32(20, true) },
        signature: { offset: Number(v.getBigUint64(24, true)), length: v.getUint32(32, true) },
      };
    };
    const valid = (t) => fromUtf8.decode(t.subarray(40, 44)) === 'JZM1' && crc32(t.subarray(0, 36)) === view(t).getUint32(36, true);
    const last = await read(size - TRAILER, TRAILER);
    if (valid(last)) return parse(last, size);
    // An interrupted append left bytes after the last complete version: find its trailer (spec 4.2, 11.2).
    const start = Math.max(PREAMBLE, size - 4 * 1024 * 1024);
    const tail = await read(start, size - start);
    for (let at = tail.length - TRAILER; at >= 0; at--) {
      if (tail[at + 40] === 0x4a && valid(tail.subarray(at, at + TRAILER))) return parse(tail.subarray(at, at + TRAILER), start + at + TRAILER);
    }
    throw new JazminFormatError('Missing trailer - the file is truncated');
  }

  /**
   * Checks every section of the file's current version, as the library's verify() does (issue #275): in a file with a
   * key or password each section's CRC-32 and authentication tag (a change to any section is caught), in a plain file
   * each CRC-32 (accidental damage only). Also the preamble and trailer values no checksum covers, and a publisher
   * signature block (whole, not who signed it). Throws a JazminFormatError naming the first section that fails.
   * `files`: the reader's embedded-file index (their blocks are sections too). quick (a plain file only): each section's
   * CRC-32 and envelope, without decompressing it. A shared file needs its owner key, which browsers never hold.
   */
  async function verifyFile(file, files, quick) {
    try {
      return await verifyWhole(file, files, quick);
    } catch (error) {
      // The file opened with this key, so a section it can't decrypt was changed: say so, as for any other section.
      if (!(error instanceof JazminKeyError)) throw error;
      const changed = new JazminFormatError(`A section could not be decrypted with the key the file opened with - the file was modified (${error.message})`);
      changed.cause = error;
      throw changed;
    }
  }

  async function verifyWhole(file, files, quick) {
    const { header, keys, salt, fileId, trailer, flags, iterations, read } = file;
    if (trailer.end !== file.size) {
      throw new JazminFormatError('The file ends in an append that did not finish, or whose end was changed: this reader opened '
        + 'the version before it. compact() keeps that version and removes the rest');
    }
    // Fields no checksum or tag covers, checked for the values the format allows (spec 4.1, 4.2, 11.2), as the library.
    const encrypted = Boolean(keys);
    const preamble = await read(0, PREAMBLE);
    const pv = view(preamble);
    const password = (flags & FLAG_PASSWORD) !== 0;
    const fixed = pv.getUint16(6, true) === 0 && pv.getUint32(60, true) === 0
      && (encrypted || preamble.subarray(24, 56).every((b) => b === 0))
      && (password ? encrypted && iterations >= MIN_KDF_ITERATIONS && iterations <= MAX_KDF_ITERATIONS : iterations === 0)
      && (!header.appendCount || (flags & FLAG_APPENDED) !== 0)
      && (await read(trailer.end - TRAILER, TRAILER)).subarray(12, 36).every((b) => b === 0);
    if (!fixed) throw new JazminFormatError('The preamble or trailer has values the format does not allow - the file was modified');

    const end = trailer.end - TRAILER; // sections lie between the preamble and the trailer
    const sections = new Map(); // offset -> { ref, sectionId, key }: each section once, however often it is referenced
    const add = (ref, sectionId, key) => {
      if (!ref?.length || sections.has(ref.offset)) return;
      if (!(ref.offset >= PREAMBLE && ref.offset + ref.length <= end)) throw new JazminFormatError(`Section '${sectionId}' lies outside the file`);
      sections.set(ref.offset, { ref: { offset: ref.offset, length: ref.length }, sectionId, key });
    };
    // A section's key, derived when it is checked: from its keyring group (spec 7.5); none in a plain file.
    const inGroup = (group) => (sectionId) => () => (keys ? file.key(sectionId, null, group) : null);
    const data = inGroup('data');
    const index = inGroup('index');
    // A catalog section that lists others is read once it is known to lie inside the file.
    const listing = async (ref, sectionId, key) => {
      add(ref, sectionId, key);
      return file.section({ offset: ref.offset, length: ref.length }, sectionId, await key());
    };

    add(trailer.header, 'header', () => (keys ? hkdf(keys.master, salt, 'JAZMIN/1/header') : null));
    const deltas = [];
    for (let d = 0; d < header.deltas.length; d++) deltas.push(readDelta(await listing(header.deltas[d], `delta/${d}`, data(`delta/${d}`))));
    if (header.files) {
      const suffix = header.files.segment ? `/${header.files.segment}` : '';
      for (const dir of header.files.directories) add(dir.section, `files/dir${suffix}`, inGroup('files')(`files/dir${suffix}`));
      for (const content of (await files()).contents.values()) {
        content.blocks.forEach((block, b) => {
          const sectionId = `file/${content.id}/${b}`;
          add(block, sectionId, () => (content.key ? hkdf(base64ToBytes(content.key), salt, `JAZMIN/1/${sectionId}`) : null));
        });
      }
    }
    for (let t = 0; t < header.tables.length; t++) {
      const table = header.tables[t];
      if (table.chunkCount * ENVELOPE > file.size) throw new JazminFormatError('Catalog: the chunk count is larger than the file can hold');
      for (const g of table.groups) if (g.definitions) add(g.definitions, `${t}/columns/${g.name}`, data(`${t}/columns/${g.name}`));
      const partitions = table.partitionTable ? readPartitionList(await listing(table.partitionTable, `${t}/partitions`, data(`${t}/partitions`))) : table.partitions;
      if (table.deletes) add(table.deletes, `${t}/deletes/${table.deletedCount}`, data(`${t}/deletes/${table.deletedCount}`));
      // Each partition's directory segments: listed in the catalog, then one more per append (in the deltas).
      const segments = new Map(partitions.map((p) => [p.id.length ? bytesToBase64Url(p.id) : WHOLE_TABLE, [...p.segments]]));
      for (const delta of deltas) {
        for (const d of delta) {
          if (d.table !== t) continue;
          for (const p of d.partitions) {
            const id = p.id.length ? bytesToBase64Url(p.id) : WHOLE_TABLE;
            segments.set(id, [...(segments.get(id) ?? []), ...p.segments]);
          }
        }
      }
      const listed = new Uint8Array(table.chunkCount); // each chunk in exactly one directory
      for (const [id, list] of segments) {
        for (let s = 0; s < list.length; s++) {
          const suffix = s ? `/${s}` : '';
          const sectionId = `${t}/dir/${id}${suffix}`;
          const directory = readDirectory(await listing(list[s], sectionId, data(sectionId)), table.groups.length);
          directory.statistics.forEach((block, b) => add(block.section, `${t}/stats/${id}/${b}${suffix}`, data(`${t}/stats/${id}/${b}${suffix}`)));
          for (const chunk of directory.chunks) {
            if (!(chunk.ordinal < table.chunkCount) || listed[chunk.ordinal]) throw new JazminFormatError('Chunk ordinals are inconsistent');
            listed[chunk.ordinal] = 1;
            chunk.parts.forEach((part, g) => {
              const partId = `${t}/chunk/${chunk.ordinal}/${table.groups[g].name}`;
              add(part, partId, data(partId));
            });
          }
        }
      }
      const missing = listed.indexOf(0);
      if (missing >= 0) throw new JazminFormatError(`Chunk ${missing} is in no chunk directory`);
      for (const ix of table.indexes) {
        const base = `${t}/index/${ix.column}/${ix.kind}${ix.segment ? `/${ix.segment}` : ''}`;
        if (ix.kind !== 'sorted') {
          add(ix.section, base, index(base));
          continue;
        }
        const directory = readIndexDirectory(await listing(ix.section, base, index(base)));
        directory.pages.forEach((page, n) => add(page, `${base}/page/${n}`, index(`${base}/page/${n}`)));
        if (directory.nulls) add(directory.nulls, `${base}/nulls`, index(`${base}/nulls`));
      }
    }

    // In file order, a batch at a time (neighbours read together): only one batch of bytes is held at once.
    let bytes = 0;
    const ordered = [...sections.values()].sort((a, b) => a.ref.offset - b.ref.offset);
    for (const batch of inBatches(ordered, (x) => x.ref)) {
      const stored = await file.readSections(batch.map((x) => x.ref));
      for (let k = 0; k < batch.length; k++) {
        const { ref, sectionId, key } = batch[k];
        if (!(ref.length >= ENVELOPE)) throw new JazminFormatError(`Section '${sectionId}' is truncated`);
        const s = stored[k] ?? await read(ref.offset, ref.length);
        const v = view(s);
        if (v.getUint32(8, true) + ENVELOPE !== ref.length) throw new JazminFormatError(`Section '${sectionId}' length mismatch`);
        if (!encrypted) {
          // The CRC-32 covers the payload, not the envelope: its fixed bytes are checked, and its codec and length by
          // decoding (quick: by the codec and, stored as is, the length).
          if (s[1] !== 0 || s[2] !== 0 || s[3] !== 0) throw new JazminFormatError(`Section '${sectionId}' has an invalid envelope`);
          if (!quick) await file.section(ref, sectionId, null, { bytes: s });
          else if (crc32(s.subarray(ENVELOPE)) !== v.getUint32(12, true)) throw new JazminFormatError(`Section '${sectionId}' failed its CRC-32 check`);
          else if (s[0] !== CODEC_NONE && s[0] !== CODEC_DEFLATE && s[0] !== CODEC_BROTLI) throw new JazminFormatError(`Section '${sectionId}' has an unknown codec`);
          else if (s[0] === CODEC_NONE && v.getUint32(4, true) !== v.getUint32(8, true)) throw new JazminFormatError(`Section '${sectionId}' length mismatch`);
        } else {
          if (crc32(s.subarray(ENVELOPE)) !== v.getUint32(12, true)) throw new JazminFormatError(`Section '${sectionId}' failed its CRC-32 check`);
          if ((s[1] & 1) === 0) throw new JazminFormatError(`Section '${sectionId}' is not encrypted but the file is`);
          const sectionKey = await key();
          const opens = sectionKey !== null && await decrypt(sectionKey, s.subarray(ENVELOPE), concat(fileId, s.subarray(0, 8), utf8.encode(sectionId)))
            .then(() => true, () => false);
          if (!opens) throw new JazminFormatError(`Section '${sectionId}' failed its authentication check - the file was modified`);
        }
        bytes += ref.length;
      }
    }

    // A publisher signature block just before the header (spec 6.9.1): whole (its footer and CRC); who signed it, and
    // what it covers, is verifyPublisher()'s to check.
    let publisherBytes = 0;
    const blockEnd = trailer.header.offset;
    if (blockEnd >= PREAMBLE + 16) {
      const footer = view(await read(blockEnd - 16, 16));
      if (footer.getUint32(12, true) === 0x53505a4a) { // 'JZPS'
        const length = footer.getUint32(0, true);
        const start = blockEnd - 16 - length;
        if (start < PREAMBLE || footer.getUint16(8, true) !== 1 || footer.getUint16(10, true) !== 0
          || crc32(await read(start, length)) !== footer.getUint32(4, true)) {
          throw new JazminFormatError('The publisher signature block before the header is damaged - the file was modified');
        }
        publisherBytes = 16 + length;
      }
    }
    const unusedBytes = end - PREAMBLE - bytes - publisherBytes;
    // Only appends leave bytes behind: in a file never appended to, every byte is a section, the trailer or the block.
    if (unusedBytes !== 0 && !header.appendCount) {
      throw new JazminFormatError(`${unusedBytes} bytes are not part of the file, which was never appended to - the file was modified`);
    }
    return { checkedBy: encrypted ? 'encryption' : 'checksum', sections: sections.size, bytes, unusedBytes, publisherBytes };
  }

  function findPage(list, id) {
    if (list.length < 4) throw new JazminFormatError('Key-slot list is truncated');
    const v = view(list);
    const count = v.getUint32(0, true);
    if (list.length !== 4 + count * PAGE_ENTRY) throw new JazminFormatError('Key-slot list has the wrong length');
    let lo = 0;
    let hi = count;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      const at = 4 + mid * PAGE_ENTRY;
      if (compareBytes(list.subarray(at, at + SLOT_ID), id) <= 0) lo = mid + 1;
      else hi = mid;
    }
    if (lo === 0) return null;
    const at = 4 + (lo - 1) * PAGE_ENTRY;
    return {
      index: lo - 1,
      offset: Number(v.getBigUint64(at + SLOT_ID, true)),
      length: v.getUint32(at + SLOT_ID + 8, true),
      digest: list.subarray(at + SLOT_ID + 12, at + PAGE_ENTRY),
    };
  }

  function findSlot(raw, id) {
    if (raw.length < 4) throw new JazminFormatError('Key-slot page is truncated');
    const v = view(raw);
    const count = v.getUint32(0, true);
    const blobsAt = 4 + count * SLOT_ENTRY;
    if (blobsAt > raw.length) throw new JazminFormatError('Key-slot page is truncated');
    let lo = 0;
    let hi = count - 1;
    while (lo <= hi) {
      const mid = (lo + hi) >>> 1;
      const at = 4 + mid * SLOT_ENTRY;
      const c = compareBytes(raw.subarray(at, at + SLOT_ID), id);
      if (c === 0) {
        const start = blobsAt + v.getUint32(at + SLOT_ID, true);
        const length = v.getUint32(at + SLOT_ID + 4, true);
        const end = start + ((length & ~ONLINE_SLOT) >>> 0);
        if (end > raw.length) throw new JazminFormatError('Key slot points outside its page');
        return { sealed: raw.subarray(start, end), online: (length & ONLINE_SLOT) !== 0 };
      }
      if (c < 0) lo = mid + 1;
      else hi = mid - 1;
    }
    return null;
  }

  /** A table reader; `register`: one handed out, built again in place when a masked column is unlocked (spec 7.6.8). */
  async function openTable(file, name, register = false) {
    const reader = await tableReader(file, name);
    if (register) file.readers.add(new WeakRef(reader));
    return reader;
  }

  /** One table of an open file: its columns (those this key may see), chunks and deleted rows. */
  async function tableReader(file, name) {
    const { header, access } = file;
    const index = name === undefined ? 0 : header.tables.findIndex((t) => t.name === name);
    if (index < 0) throw new JazminError(`This file has no table '${name}' (tables: ${header.tables.map((t) => `'${t.name}'`).join(', ')})`);
    const table = header.tables[index];
    const counted = table.groups.reduce((n, g) => n + (g.definitions ? g.columnCount : g.columns.length), 0);
    if (counted !== table.columnCount || counted > file.size) throw new JazminFormatError('Catalog: the column count does not match the column groups');
    if (table.chunkCount * ENVELOPE > file.size) throw new JazminFormatError('Catalog: the chunk count is larger than the file can hold');
    const requireDigest = Boolean(access);

    // Column groups: restricted ones are read with the group's secret, when this key has it.
    const columns = new Array(table.columnCount).fill(null);
    const groups = [];
    for (const g of table.groups) {
      let defs = g.columns;
      let visible = true;
      let secret = null;
      if (access) {
        secret = await file.columnSecret(g.name);
        visible = Boolean(secret);
      }
      if (g.definitions && visible) {
        const sectionId = `${index}/columns/${g.name}`;
        const raw = await file.section(g.definitions, sectionId, await file.key(sectionId, secret), { requireDigest });
        defs = [];
        readMessage(raw, (f, v) => {
          if (f === 1) defs.push(readColumn(v));
        });
      }
      for (const c of visible ? defs : []) {
        if (c.position >= table.columnCount || columns[c.position]) throw new JazminFormatError('Column positions are inconsistent');
        columns[c.position] = c;
      }
      groups.push({ name: g.name, secret, visible, cols: visible ? defs.map((c) => c.position).sort((a, b) => a - b) : [] });
    }
    // Spec 6.2: column names are unique. A damaged catalog that repeats one would give one column's values as the
    // other's.
    const names = new Set();
    for (const c of columns) {
      if (!c) continue;
      if (names.has(c.name)) throw new JazminFormatError(`Catalog: two columns are named '${c.name}'`);
      names.add(c.name);
    }

    // Partitions this key may read, with their directory segments (inline, partition table, deltas).
    let partitions = table.partitions;
    if (table.partitionTable) {
      const sectionId = `${index}/partitions`;
      partitions = readPartitionList(await file.section(table.partitionTable, sectionId, await file.key(sectionId, access?.header), { requireDigest }));
    }
    const segments = new Map(partitions.map((p) => [p.id.length ? bytesToBase64Url(p.id) : WHOLE_TABLE, [...p.segments]]));
    for (let d = 0; d < header.deltas.length; d++) {
      const sectionId = `delta/${d}`;
      for (const t of readDelta(await file.section(header.deltas[d], sectionId, await file.key(sectionId, access?.header), { requireDigest }))) {
        if (t.table !== index) continue;
        for (const p of t.partitions) {
          const id = p.id.length ? bytesToBase64Url(p.id) : WHOLE_TABLE;
          segments.set(id, [...(segments.get(id) ?? []), ...p.segments]);
        }
      }
    }
    const chunks = [];
    const dirSegments = []; // { partition, suffix, chunks, statistics, loaded: block number -> promise of its loading }
    const groupCount = table.groups.length;
    let hiddenRows = 0;
    // The chunk directories (one more per append) are read by the first query that needs them (route), as the library's
    // reader does, so that a file opens as fast after many appends as after none. An access key other than the owner's
    // reads its own now: rowCount needs them.
    let unread = [...segments]; // the partitions and their directory segments, until they are read
    let directoriesLoading = null; // their loading, once started
    const ensureDirectories = () => (directoriesLoading ??= (async () => {
      const pending = unread;
      unread = null;
      // The partitions' directories are read a few at a time, and used in the order they are listed. In a function of
      // its own, given the list, so that neither is kept with the reader.
      await (async (listed) => {
        const secrets = [];
        for (const batch of inBatches(listed, () => null)) secrets.push(...await Promise.all(batch.map(([id]) => (access ? file.gate(() => file.partitionSecret(id)) : null))));
        const toRead = [];
        listed.forEach(([id, list], p) => {
          const secret = secrets[p];
          if (access && !(secret && groups.some((g) => g.visible))) return; // another key's partition: not read
          list.forEach((ref, s) => toRead.push({ id, s, ref, secret, sectionId: `${index}/dir/${id}${s ? `/${s}` : ''}` }));
        });
        // Read a batch at a time, so that only one batch of their bytes is held at once.
        for (const batch of inBatches(toRead, (t) => t.ref)) {
          const stored = await file.readSections(batch.map((t) => t.ref));
          const directories = await Promise.all(batch.map(({ ref, secret, sectionId }, k) => file.gate(async () => (
            readDirectory(await file.section(ref, sectionId, await file.key(sectionId, secret), { requireDigest, bytes: stored[k] }), groupCount)))));
          batch.forEach(({ id, s, secret }, k) => {
            const segmentChunks = directories[k].chunks.map((c) => ({ ...c, partition: id, partitionSecret: secret, stats: [] }));
            chunks.push(...segmentChunks);
            dirSegments.push({ partition: id, suffix: s ? `/${s}` : '', chunks: segmentChunks, statistics: directories[k].statistics, loaded: new Map() });
          });
        }
      })(pending);
      chunks.sort((a, b) => a.ordinal - b.ordinal);
      for (let i = 1; i < chunks.length; i++) if (chunks[i].ordinal === chunks[i - 1].ordinal) throw new JazminFormatError('Chunk ordinals are inconsistent');
    })());
    const lazy = !access || access.isOwner;
    if (!lazy) await ensureDirectories();

    let deleted = [];
    if (table.deletes) {
      const sectionId = `${index}/deletes/${table.deletedCount}`;
      deleted = readPostingsSection(await file.section(table.deletes, sectionId, await file.key(sectionId, access?.header), { requireDigest }));
    }
    const deletedSet = new Set(deleted);
    /** Rows of a chunk not deleted by appends (`deleted` is sorted). */
    const liveRows = (chunk) => {
      const below = (id) => {
        let lo = 0;
        let hi = deleted.length;
        while (lo < hi) {
          const mid = (lo + hi) >>> 1;
          if (deleted[mid] < id) lo = mid + 1;
          else hi = mid;
        }
        return lo;
      };
      return chunk.rowCount - (below(chunk.rowStart + chunk.rowCount) - below(chunk.rowStart));
    };
    const visibleColumns = columns.filter(Boolean).map(({ position, ...c }) => c);
    // Lazy: every row is this reader's (as the library's rowCount); an access key counts the rows of its own chunks.
    const visibleRows = lazy ? table.rowCount - deleted.length
      : chunks.reduce((n, c) => n + c.rowCount, 0) - deleted.filter((id) => chunks.some((c) => id >= c.rowStart && id < c.rowStart + c.rowCount)).length;
    hiddenRows = table.rowCount - table.deletedCount - visibleRows;

    /**
     * A chunk's columns: `values` by column position (null where not decoded) and the positions decoded. `wanted` (by
     * column position) limits the columns decoded; a column group none of whose columns is wanted is not read.
     * `datesAsMs` gives datetimes as milliseconds instead of Date objects; `types` (by column position) other
     * definitions to decode with (nested columns with fields left out). A query that decodes a chunk in two passes
     * passes the same `read` ({ raws: Map, counted }) to both: each section is read and decompressed once.
     */
    async function chunkColumns(chunk, wanted = null, datesAsMs = false, types = null, read = null, rows = null, positions = null) {
      const values = new Array(table.columnCount).fill(null);
      const decodedCols = [];
      for (let g = 0; g < groups.length; g++) {
        const group = groups[g];
        if (!group.visible || !group.cols.length) continue;
        const groupWanted = wanted && group.cols.map((c) => wanted[c]);
        if (groupWanted && !groupWanted.includes(true)) continue;
        const sectionId = `${index}/chunk/${chunk.ordinal}/${group.name}`;
        const key = access
          ? await hkdf(concat(chunk.partitionSecret, group.secret), file.salt, `JAZMIN/1/${sectionId}`)
          : await file.key(sectionId, null);
        let raw = read?.raws.get(g);
        if (!raw) {
          raw = await file.section(chunk.parts[g], sectionId, key, { requireDigest, bytes: read?.stored?.get(g) });
          read?.raws.set(g, raw);
        }
        const groupTypes = group.cols.map((c) => types?.[c] ?? streamType(columns[c]));
        const cols = positions
          ? decodeColumnarAt(raw, groupTypes, chunk.rowCount, chunk.ordinal, groupWanted, positions, datesAsMs)
          : decodeColumnar(raw, groupTypes, chunk.rowCount, chunk.ordinal, groupWanted, datesAsMs, rows);
        group.cols.forEach((c, j) => {
          if (groupWanted && !groupWanted[j]) return;
          values[c] = cols[j];
          decodedCols.push(c);
        });
      }
      if (file.cost) {
        if (!read?.counted) file.cost.chunksRead++;
        if (read) read.counted = true;
        file.cost.columnsDecoded += decodedCols.length;
      }
      return { values, decodedCols };
    }

    /**
     * A chunk's rows as objects, by position in the chunk (rows deleted by appends are null). `wanted` (by column
     * position) limits the columns decoded; a column group none of whose columns is wanted is not read.
     */
    async function chunkRows(chunk, wanted = null) {
      const { values, decodedCols } = await chunkColumns(chunk, wanted);
      const rows = new Array(chunk.rowCount);
      for (let r = 0; r < chunk.rowCount; r++) {
        if (deletedSet.has(chunk.rowStart + r)) {
          rows[r] = null;
          continue;
        }
        const row = {};
        for (const i of decodedCols) setField(row, columns[i].name, values[i][r]);
        rows[r] = row;
      }
      return rows;
    }

    // ---- planning (as the library's reader): statistics, sort order, indexes ----
    const planColumnsList = columns.filter(Boolean);
    const byOrdinal = new Map(chunks.map((c) => [c.ordinal, c]));
    const chunkBytes = (chunk) => chunk.parts.reduce((n, part) => n + part.length, 0);
    const groupOfColumn = new Map();
    groups.forEach((g) => g.cols.forEach((c) => groupOfColumn.set(c, g)));

    /** Loads the statistics of these columns for every directory segment that has them. */
    // Blocks are read a few at a time; a block another query is loading is waited for, not read again.
    // With many partitions, their blocks are read together (readSections).
    async function ensureStats(cols) {
      const loading = [];
      const added = [];
      for (const segment of dirSegments) {
        for (let b = 0; b < segment.statistics.length; b++) {
          const block = segment.statistics[b];
          if (!block.columns.some((c) => cols.has(c))) continue;
          if (!segment.loaded.has(b)) {
            const job = { segment, b, block };
            added.push(job);
            segment.loaded.set(b, new Promise((resolve) => { job.start = resolve; })
              .then((bytes) => file.gate(() => loadStats(segment, b, block, bytes)))
              .then(() => segment.loaded.set(b, STATS_LOADED))); // loaded: one shared promise, none kept per block
          }
          loading.push(segment.loaded.get(b));
        }
      }
      // A batch at a time. A read that fails here is tried again by each block alone, which then fails with its own error.
      for (const batch of inBatches(added, (job) => job.block.section)) {
        const stored = dirSegments.length > 1 ? await file.readSections(batch.map((job) => job.block.section)).catch(() => []) : [];
        batch.forEach((job, k) => job.start(stored[k] ?? null));
        await Promise.allSettled(batch.map((job) => job.segment.loaded.get(job.b)));
      }
      await Promise.all(loading);
    }

    /** Reads one statistics block of a directory segment into its chunks' stats (`bytes`: as stored, read already). */
    async function loadStats(segment, b, block, bytes) {
      if (block.columns.some((c) => !(c >= 0 && c < table.columnCount))) throw new JazminFormatError('Statistics block lists unknown columns');
      const group = groupOfColumn.get(block.columns[0]);
      if (!group || !group.visible) return; // a column group this key cannot see
      const sectionId = `${index}/stats/${segment.partition}/${b}${segment.suffix}`;
      const key = access
        ? await hkdf(concat(segment.chunks[0]?.partitionSecret ?? await file.partitionSecret(segment.partition), group.secret), file.salt, `JAZMIN/1/${sectionId}`)
        : await file.key(sectionId, null);
      const entries = readStatistics(await file.section(block.section, sectionId, key, { requireDigest, bytes }));
      if (entries.length !== block.columns.length) throw new JazminFormatError('Statistics block does not match its columns');
      block.columns.forEach((col, k) => {
        const e = entries[k];
        const n = segment.chunks.length;
        if (e.nulls.length !== n || e.min.length !== n || e.max.length !== n) throw new JazminFormatError('Statistics do not match the chunk directory');
        const type = columns[col]?.type;
        if (!type) return;
        segment.chunks.forEach((chunk, i) => {
          chunk.stats[col] = { nulls: e.nulls[i], min: decodeBound(type, e.min[i]), max: decodeBound(type, e.max[i]) };
        });
        if (e.leaves.length) loadLeafStats(segment, col, e.leaves);
      });
    }

    /** A nested column's leaf statistics for one segment (spec 6.4): each leaf named once, with an entry per chunk. */
    function loadLeafStats(segment, col, leaves) {
      const column = columns[col];
      if (!isNested(column.type)) throw new JazminFormatError('Statistics list fields of a column that has none');
      const seen = new Set();
      const n = segment.chunks.length;
      for (const leaf of leaves) {
        const type = leafType(column, leaf.path);
        if (!type) throw new JazminFormatError('Statistics name a field that does not exist');
        const key = leaf.path.join(',');
        if (seen.has(key)) throw new JazminFormatError('Statistics name a field twice');
        seen.add(key);
        if (leaf.counts.length !== n || leaf.nulls.length !== n || leaf.min.length !== n || leaf.max.length !== n) {
          throw new JazminFormatError('Statistics do not match the chunk directory');
        }
        segment.chunks.forEach((chunk, i) => {
          if (!(leaf.nulls[i] <= leaf.counts[i])) throw new JazminFormatError('Statistics count more nulls than values');
          const byPath = ((chunk.leafStats ??= [])[col] ??= new Map());
          byPath.set(key, { count: Number(leaf.counts[i]), nulls: Number(leaf.nulls[i]), min: decodeBound(type, leaf.min[i]), max: decodeBound(type, leaf.max[i]) });
        });
      }
    }

    const statsOf = (chunk) => (col) => chunk.stats[col];
    const leavesOf = (chunk) => (col, path) => chunk.leafStats?.[col]?.get(path);
    const chunkMayMatch = (plan, chunk) => !plan || mayMatch(plan, statsOf(chunk), chunk.rowCount, leavesOf(chunk));

    /** The chunks a scan reads: on the leading sort column, a binary search on chunk statistics; then statistics. */
    function scanList(plan) {
      let list = chunks;
      const leading = table.sortedBy[0];
      const sortColumn = leading !== undefined ? planColumnsList.find((c) => c.name === leading) : undefined;
      const bounds = plan && sortColumn ? sortBounds(plan, sortColumn.position) : null;
      if (bounds && chunks.every((c) => { const st = c.stats[sortColumn.position]; return st && st.min !== undefined && st.max !== undefined && st.nulls === 0; })) {
        const cmp = (a, b) => keyCompare(sortColumn.type, a, b);
        const stat = (i) => chunks[i].stats[sortColumn.position];
        const firstWhere = (test) => {
          let lo = 0;
          let hi = chunks.length;
          while (lo < hi) {
            const mid = (lo + hi) >>> 1;
            if (test(stat(mid))) hi = mid;
            else lo = mid + 1;
          }
          return lo;
        };
        const from = bounds.low === undefined ? 0 : firstWhere((st) => (bounds.lowInclusive ? cmp(st.max, bounds.low) >= 0 : cmp(st.max, bounds.low) > 0));
        const to = bounds.high === undefined ? chunks.length : firstWhere((st) => (bounds.highInclusive ? cmp(st.min, bounds.high) > 0 : cmp(st.min, bounds.high) >= 0));
        list = chunks.slice(from, Math.max(from, to));
      }
      return list.filter((c) => chunkMayMatch(plan, c));
    }

    // Indexes: files that are not access-controlled (in those, indexes are the owner's alone).
    const loadedIndexes = new Map();
    async function indexOf(column, kind) {
      const cacheKey = `${column}/${kind}`;
      if (loadedIndexes.has(cacheKey)) return loadedIndexes.get(cacheKey);
      let result;
      const refs = access || table.sortedBy[0] === column ? [] : table.indexes.filter((ix) => ix.column === column && ix.kind === kind);
      const type = planColumnsList.find((c) => c.name === column)?.type;
      if (refs.length && type) {
        const readIndex = async (sectionId, ref) => {
          if (file.cost) file.cost.indexPagesRead++;
          return file.section(ref, sectionId, await file.key(sectionId, null, 'index'));
        };
        const sectionIdOf = (ix) => `${index}/index/${column}/${kind}${ix.segment ? `/${ix.segment}` : ''}`;
        const combine = (parts) => (parts.length === 1 ? parts[0] : new CompositeIndex(parts));
        if (kind === 'trigram') {
          result = new LazyTrigramIndex(refs.reduce((n, ix) => n + ix.section.length, 0), () => Promise.all(refs.map((ix) => readIndex(sectionIdOf(ix), ix.section))));
        } else {
          const parts = [];
          for (const ix of refs) {
            const sectionId = sectionIdOf(ix);
            parts.push(new PagedIndex(readIndexDirectory(await readIndex(sectionId, ix.section)), type, (part, ref) => readIndex(`${sectionId}/${part}`, ref),
              file.header.readerFeatures.includes('index-deltas')));
          }
          result = combine(parts);
        }
      }
      loadedIndexes.set(cacheKey, result);
      return result;
    }

    /** The chunk holding a row id, or undefined. */
    function chunkFor(rowId) {
      let lo = 0;
      let hi = chunks.length - 1;
      if (hi < 0) return undefined;
      while (lo < hi) {
        const mid = (lo + hi + 1) >>> 1;
        if (chunks[mid].rowStart <= rowId) lo = mid;
        else hi = mid - 1;
      }
      const c = chunks[lo];
      return rowId >= c.rowStart && rowId < c.rowStart + c.rowCount ? c : undefined;
    }

    /**
     * How a filtered query reads (as the library's #candidates): the chunks a scan would read, or - when an index
     * lookup reads less than they do - the index's candidate rows in them. { runs: [{ chunk, from, to }], rowIds }
     * (from..to: the chunk's candidates in rowIds; rowIds null: every row of each chunk is checked).
     */
    async function route(plan) {
      await ensureDirectories();
      if (!plan) return { runs: chunks.map((chunk) => ({ chunk })), rowIds: null };
      const cols = planColumns(plan);
      const leading = planColumnsList.find((c) => c.name === table.sortedBy[0]);
      if (leading) cols.add(leading.position);
      await ensureStats(cols);
      const scan = scanList(plan);
      let budget = 0;
      let scanRows = 0;
      let smallest = Infinity;
      for (const chunk of scan) {
        budget += chunkBytes(chunk);
        scanRows += chunk.rowCount;
        smallest = Math.min(smallest, chunkBytes(chunk));
      }
      const lookup = await indexPlan(plan, indexOf, Math.max(scan.length ? budget - smallest : 0, SMALL_LOOKUP_BYTES), scanRows);
      const candidates = lookup ? await lookup.rows() : null;
      if (candidates === null) return { runs: scan.map((chunk) => ({ chunk })), rowIds: null };
      const inScan = new Set(scan);
      const rowIds = candidates.filter((id) => inScan.has(chunkFor(id)));
      const runs = [];
      for (let i = 0; i < rowIds.length;) {
        const chunk = chunkFor(rowIds[i]);
        let j = i + 1;
        while (j < rowIds.length && rowIds[j] < chunk.rowStart + chunk.rowCount) j++;
        runs.push({ chunk, from: i, to: j });
        i = j;
      }
      return { runs, rowIds };
    }

    /** By column position: the columns a query decodes - those its filter reads and those it returns. */
    function wantedColumns(plan, select) {
      const used = planColumns(plan);
      if (select) for (const name of select) used.add(planColumnsList.find((c) => c.name === name)?.position);
      else for (const c of planColumnsList) used.add(c.position);
      return Array.from({ length: table.columnCount }, (_, i) => used.has(i));
    }

    /** Rows of a query, chunk by chunk: { row } for each match, after skipping `offset` (whole chunks unread). */
    /**
     * Rows matching a filter. With `sink`, no rows are yielded: sink(values, from, to) is called instead for rows
     * from..to-1 of a chunk, with its decoded columns by position, which is all columnArrays() needs. Without a filter,
     * no row object is built at all, unbroken runs of rows go to the sink together, and dates are milliseconds.
     */
    // `only` (matchesReversed): the plan and candidates, worked out already, and the chunk runs to read.
    async function* matches(filter, given = {}, sink = null, only = null) {
      const { offset = 0, limit = Infinity, select, signal, onProgress, reverse = false } = rowBounds(given);
      if (typeof reverse !== 'boolean') throw new JazminError('reverse must be true or false');
      if (reverse && !only) {
        yield* matchesReversed(filter, { offset, limit, select, signal, onProgress });
        return;
      }
      signal?.throwIfAborted();
      const match = filter ? compileFilter(filter, visibleColumns) : null;
      if (select) for (const name of select) if (!visibleColumns.some((c) => c.name === name)) throw new JazminError(`Unknown column '${name}' in select`);
      if (select) selectedOnce(select);
      const plan = only ? only.plan : planOf(filter, planColumnsList);
      const { runs, rowIds } = only ?? await route(plan);
      if (match) {
        yield* filtered(match, plan, runs, rowIds, { offset, limit, select, signal, onProgress }, sink);
        return;
      }
      const wanted = wantedColumns(plan, select);
      let skipped = 0;
      let yielded = 0;
      for (let i = 0; i < runs.length; i++) {
        // Progress after each chunk (reported as the next one starts), and Stop between chunks.
        if (i) onProgress?.({ done: i, total: runs.length, matches: skipped + yielded });
        signal?.throwIfAborted();
        const { chunk, from, to } = runs[i];
        if (yielded >= limit) return;
        // Chunks wholly before the offset whose every row matches are counted, not read.
        if (rowIds === null && skipped < offset && offset - skipped >= liveRows(chunk) && (!plan || mustMatch(plan, statsOf(chunk), chunk.rowCount))) {
          skipped += liveRows(chunk);
          continue;
        }
        if (sink && !match) {
          const { values } = await chunkColumns(chunk, wanted, true);
          let runFrom = -1;
          let runTo = -1;
          const count = rowIds === null ? chunk.rowCount : to - from;
          for (let k = 0; k < count && yielded < limit; k++) {
            const r = rowIds === null ? k : rowIds[from + k] - chunk.rowStart;
            if (deletedSet.has(chunk.rowStart + r)) continue;
            if (skipped < offset) {
              skipped++;
              continue;
            }
            yielded++;
            if (r !== runTo) {
              if (runFrom >= 0) sink(values, runFrom, runTo);
              runFrom = r;
            }
            runTo = r + 1;
          }
          if (runFrom >= 0) sink(values, runFrom, runTo);
          continue;
        }
        const rows = await chunkRows(chunk, wanted);
        const count = rowIds === null ? rows.length : to - from;
        for (let k = 0; k < count; k++) {
          const row = rows[rowIds === null ? k : rowIds[from + k] - chunk.rowStart];
          if (row === null) continue;
          if (skipped < offset) {
            skipped++;
            continue;
          }
          yield select ? Object.fromEntries(select.map((name) => [name, row[name]])) : row;
          if (++yielded >= limit) return;
        }
      }
      if (runs.length) onProgress?.({ done: runs.length, total: runs.length, matches: skipped + yielded });
    }

    /**
     * Rows last first, as the library's reverse: the chunks the query reads, from the last; each one's matching rows read
     * as matches() reads them and given last first. Chunks an offset passes over whole are counted, not read.
     */
    async function* matchesReversed(filter, { offset, limit, select, signal, onProgress }) {
      signal?.throwIfAborted();
      if (select) for (const name of select) if (!visibleColumns.some((c) => c.name === name)) throw new JazminError(`Unknown column '${name}' in select`);
      if (select) selectedOnce(select);
      const plan = planOf(filter, planColumnsList);
      const { runs, rowIds } = await route(plan);
      let skipped = 0;
      let yielded = 0;
      for (let i = runs.length - 1, done = 0; i >= 0 && yielded < limit; i--, done++) {
        if (done) onProgress?.({ done, total: runs.length, matches: skipped + yielded });
        signal?.throwIfAborted();
        const { chunk } = runs[i];
        if (rowIds === null && skipped < offset && offset - skipped >= liveRows(chunk) && (!plan || mustMatch(plan, statsOf(chunk), chunk.rowCount))) {
          skipped += liveRows(chunk);
          continue;
        }
        const rows = [];
        for await (const row of matches(filter, { select }, null, { plan, runs: [runs[i]], rowIds })) rows.push(row);
        for (let k = rows.length - 1; k >= 0 && yielded < limit; k--) {
          if (skipped < offset) {
            skipped++;
            continue;
          }
          yielded++;
          yield rows[k];
        }
      }
      if (runs.length) onProgress?.({ done: runs.length, total: runs.length, matches: skipped + yielded });
    }

    /**
     * How a filtered query decodes, as the library's reader: the filter's columns first - a nested column the rows
     * don't return with only the fields the filter reads - and the columns the rows return only for chunks with
     * matching rows. `returned`: positions of the columns rows return (null: none, as for counting).
     */
    function filterDecoding(plan, returned) {
      const filterCols = [...planColumns(plan)];
      const filterWanted = Array.from({ length: table.columnCount }, (_, c) => filterCols.includes(c));
      const restWanted = Array.from({ length: table.columnCount }, (_, c) => !filterWanted[c] && Boolean(returned?.includes(c)));
      const types = new Array(table.columnCount).fill(null);
      for (const c of filterCols) if (isNested(columns[c].type) && !returned?.includes(c)) types[c] = filterReads(columns[c], plan);
      return { filterCols, filterWanted, restWanted, anyRest: restWanted.includes(true), types };
    }

    /**
     * The filter's matches in one chunk: positions of its rows (deleted ones left out) that `match` accepts, checked on
     * one object holding the filter's columns of a row, filled again for each row.
     */
    function chunkHits(chunk, values, filterCols, match, probe, rowIds, from, to) {
      const hits = [];
      const count = rowIds === null ? chunk.rowCount : to - from;
      for (let k = 0; k < count; k++) {
        const r = rowIds === null ? k : rowIds[from + k] - chunk.rowStart;
        if (deletedSet.has(chunk.rowStart + r)) continue;
        for (const c of filterCols) setField(probe, columns[c].name, values[c][r]);
        if (match(probe)) hits.push(r);
      }
      return hits;
    }

    /** Rows matching a filter (see matches), decoded as filterDecoding says. */
    async function* filtered(match, plan, runs, rowIds, { offset, limit, select, signal, onProgress }, sink) {
      const returned = select ? select.map((name) => planColumnsList.find((c) => c.name === name).position) : planColumnsList.map((c) => c.position);
      const { filterCols, filterWanted, restWanted, anyRest, types } = filterDecoding(plan, returned);
      const probe = {};
      let skipped = 0;
      let yielded = 0;
      for (let run = 0; run < runs.length; run++) {
        if (run) onProgress?.({ done: run, total: runs.length, matches: skipped + yielded });
        signal?.throwIfAborted();
        const { chunk, from, to } = runs[run];
        if (yielded >= limit) return;
        // Chunks wholly before the offset whose every row matches are counted, not read.
        if (rowIds === null && skipped < offset && offset - skipped >= liveRows(chunk) && mustMatch(plan, statsOf(chunk), chunk.rowCount)) {
          skipped += liveRows(chunk);
          continue;
        }
        const read = { raws: new Map(), counted: false }; // the chunk's sections, read once for both passes
        const few = chunk.rowCount * FEW_ROWS;
        let values;
        let hits;
        let aligned = false; // values hold one value per hit, not one per row
        if (rowIds !== null && to - from <= few) {
          // A few index candidates: only their values of the filter's columns are decoded.
          const positions = [];
          for (let k = from; k < to; k++) if (!deletedSet.has(rowIds[k])) positions.push(rowIds[k] - chunk.rowStart);
          ({ values } = await chunkColumns(chunk, filterWanted, false, types, read, null, positions));
          hits = [];
          const kept = [];
          for (let k = 0; k < positions.length; k++) {
            for (const c of filterCols) setField(probe, columns[c].name, values[c][k]);
            if (!match(probe)) continue;
            hits.push(positions[k]);
            kept.push(k);
          }
          for (const c of filterCols) values[c] = kept.map((k) => values[c][k]);
          aligned = true;
        } else {
          ({ values } = await chunkColumns(chunk, filterWanted, false, types, read));
          hits = chunkHits(chunk, values, filterCols, match, probe, rowIds, from, to);
          if (hits.length <= few) {
            for (const c of filterCols) values[c] = hits.map((r) => values[c][r]);
            aligned = true;
          }
        }
        if (!hits.length) continue;
        if (anyRest && aligned) {
          // Few rows match: the returned columns are decoded for them alone (the values between them are passed over).
          const more = await chunkColumns(chunk, restWanted, false, null, read, null, hits);
          for (let c = 0; c < table.columnCount; c++) if (restWanted[c]) values[c] = more.values[c];
        } else if (anyRest) {
          // The returned columns' text, decimal, json and binary values are made only for the matching rows.
          const matching = new Uint8Array(chunk.rowCount);
          for (const r of hits) matching[r] = 1;
          const more = await chunkColumns(chunk, restWanted, false, null, read, matching);
          for (let c = 0; c < table.columnCount; c++) if (restWanted[c]) values[c] = more.values[c];
        }
        for (let h = 0; h < hits.length; h++) {
          if (skipped < offset) {
            skipped++;
            continue;
          }
          yielded++;
          const i = aligned ? h : hits[h];
          if (sink) sink(values, i, i + 1);
          else {
            const row = {};
            for (const c of returned) setField(row, columns[c].name, values[c][i]);
            yield row;
          }
          if (yielded >= limit) return;
        }
      }
      if (runs.length) onProgress?.({ done: runs.length, total: runs.length, matches: skipped + yielded });
    }

    // Embedded files this key can see (spec 6.8): directories merged by path.
    let fileIndex = null;
    let shapeList = null; // saved shapes this key can use, worked out once
    async function files() {
      if (fileIndex) return fileIndex;
      const entries = new Map();
      const contents = new Map();
      const shapes = new Map();
      const locks = new Map(); // id -> { id, kind, salt, iterations, keys: Map(content id -> sealed key) }
      const member = header.files;
      if (member) {
        const suffix = member.segment ? `/${member.segment}` : '';
        for (const dir of member.directories) {
          let sectionId;
          let key;
          if (!access) {
            sectionId = `files/dir${suffix}`;
            key = await file.key(sectionId, null, 'files');
          } else {
            const secret = access.isOwner ? await hkdf(access.owner, file.salt, `JAZMIN/1/file-group/${dir.group}`) : access.files.get(dir.group);
            if (!secret) continue; // a group this key does not see
            sectionId = `files/dir/${dir.group}${suffix}`;
            key = await hkdf(secret, file.salt, `JAZMIN/1/${sectionId}`);
          }
          const directory = checkFileDirectory(parseJson(fromUtf8.decode(await file.section(dir.section, sectionId, key, { requireDigest })), 'An embedded-file directory', true));
          for (const c of directory.contents) contents.set(c.id, c);
          for (const l of directory.locks ?? []) {
            if (!locks.has(l.id)) {
              locks.set(l.id, { id: l.id, kind: l.kind, salt: base64ToBytes(l.salt), iterations: l.iterations, keys: new Map(), keyService: keyServiceAddress(l.keyService) });
            }
            const lock = locks.get(l.id);
            for (const [id, sealed] of Object.entries(l.keys)) if (!lock.keys.has(id)) lock.keys.set(id, sealed);
          }
          for (const f of directory.files) {
            const known = entries.get(f.path);
            const page = access ? pageOf(f.page) : undefined; // a page only this group's keys know of (spec 6.8)
            // Seen through several groups: an action is allowed when any of them allows it.
            if (known) {
              known.actions = mergeActions(known.actions, fileActions(f.actions));
              if (page && !known.page) known.page = page;
            } else {
              entries.set(f.path, { path: f.path, type: f.type, content: f.content, actions: fileActions(f.actions), ...(page ? { page } : {}) });
            }
          }
          for (const s of directoryShapes(directory)) {
            if (shapes.has(s.name)) continue;
            shapes.set(s.name, {
              name: s.name, ...(s.description ? { description: s.description } : {}), ...(s.default ? { default: true } : {}),
              ...(s.table === undefined ? {} : { table: s.table }), ...(s.groups ? { groups: s.groups.includes('*') ? ['*'] : s.groups } : {}), shape: s.shape,
            });
          }
        }
        for (const e of entries.values()) if (!contents.has(e.content)) throw new JazminFormatError(`Embedded file '${e.path}' refers to missing content`);
      }
      // The key service of the file's online locks that don't name their own (spec 6.8.2).
      let keyService;
      try {
        keyService = member?.package ? keyServiceAddress(JSON.parse(member.package)?.keyService) : undefined;
      } catch {
        keyService = undefined;
      }
      return (fileIndex = { entries, contents, shapes, locks, contentKeys: new Map(), keyService });
    }

    // Locks opened, with every table of this file: id -> lock key. The browser never holds a shared file's owner key.
    file.unlocked ??= new Map();

    // A lock, from the file directories (stored files) or the key slot's masked columns (spec 7.6.8).
    const lockRecord = (locks, id) => locks.get(id) ?? access?.masks.locks.get(id);

    // Where an online lock's unlock token comes from (spec 6.8.2): the lock's own key service, else the file's.
    const lockInfo = ({ locks, keyService }, id) => {
      const lock = lockRecord(locks, id);
      const service = lock && lock.kind !== 'password' ? lock.keyService ?? keyService : undefined;
      return { id, ...(lock ? { kind: lock.kind } : {}), unlocked: file.unlocked.has(id), ...(service ? { keyService: service } : {}) };
    };

    /** A stored content's key: from its directory, or (locked) unsealed with its lock's key; throws while locked. */
    async function contentKey(content, path) {
      if (content.lock === undefined) {
        if (!content.key && (file.keys || access)) throw new JazminFormatError(`Embedded content ${content.id} has no key in an encrypted file`);
        return content.key ? base64ToBytes(content.key) : null;
      }
      const index = await files();
      if (index.contentKeys.has(content.id)) return index.contentKeys.get(content.id);
      const lock = index.locks.get(content.lock);
      if (!lock) {
        throw new JazminFormatError(`File '${path}' names lock '${content.lock}', which the file no longer has: its key is lost `
          + '(a JAZMIN library older than 1.7 may have appended to the file)');
      }
      const key = file.unlocked.get(content.lock);
      if (!key) throw new JazminFileLockedError(`File '${path}' is locked (lock '${content.lock}'): unlock it with ${lockNeeds(lock.kind)}`, path, content.lock, lock.kind);
      const sealed = lock.keys.get(String(content.id));
      if (sealed === undefined) throw new JazminFormatError(`Embedded content ${content.id} has no key for lock '${content.lock}'`);
      const opened = await decrypt(key, base64ToBytes(sealed), sealAad(content.lock, content.id));
      index.contentKeys.set(content.id, opened);
      return opened;
    }

    async function block(content, b, contentKeyBytes) {
      const ref = content.blocks[b];
      const sectionId = `file/${content.id}/${b}`;
      const key = contentKeyBytes ? await hkdf(contentKeyBytes, file.salt, `JAZMIN/1/${sectionId}`) : null;
      const bytes = await file.section({ offset: ref.offset, length: ref.length, digest: ref.digest ? base64ToBytes(ref.digest) : null }, sectionId, key, { requireDigest });
      if (bytes.length !== Math.min(content.blockSize, content.size - b * content.blockSize)) {
        throw new JazminFormatError(`Section '${sectionId}' has the wrong length for its embedded file`);
      }
      return bytes;
    }

    // A file whose grants limit what keys send back stores the document's edit settings as editByKey (spec 7.9.1).
    const storedPackage = header.files?.package ? parseJson(header.files.package, 'Package settings', true) : undefined;
    // Spec 6.8: the settings are a JSON object. Any other JSON value is damage, as text that is not JSON is.
    if (storedPackage !== undefined && (storedPackage === null || typeof storedPackage !== 'object' || Array.isArray(storedPackage))) {
      throw new JazminFormatError('Package settings are not a JSON object');
    }
    const settings = storedPackage?.editByKey === undefined ? storedPackage
      : (({ editByKey, ...rest }) => (rest.edit === undefined ? { ...rest, edit: editByKey } : rest))(storedPackage);
    const limitsFile = header.writerFeatures.includes('edit-limits') || storedPackage?.editByKey !== undefined;
    const ownLimit = access && !access.isOwner ? readEditLimit(access.editLimit, limitsFile) : null;
    const editTable = settings?.edit ? settings.edit.table ?? header.tables[0]?.name : null;
    const edit = !editSettings(settings?.edit) ? null : !access || access.isOwner ? settings.edit
      : effectiveEdit(settings.edit, ownLimit.edit, editTable === table.name ? new Set(visibleColumns.map((c) => c.name)) : null, ownLimit.lost);

    return {
      /** Names of the file's tables, in order. */
      tables: header.tables.map((t) => t.name),
      /** Name of this table. */
      table: table.name,
      columns: visibleColumns,
      metadata: file.metadata,
      sortedBy: table.sortedBy.length ? [...table.sortedBy] : undefined,
      /** The whole order when a key compares text another way (spec 6.7): [{ column, nocase?, natural? }]; else undefined. */
      sort: table.sort.length ? table.sort.map((k) => ({ ...k })) : undefined,
      /** Rows this key can read (deleted rows left out). */
      rowCount: visibleRows,
      /** Rows of this table this key may not see. */
      hiddenRowCount: Math.max(0, hiddenRows),
      encrypted: Boolean(file.keys || access),
      /** The file's id (hex), as the library's reader.fileId; a rewrite gives the file a new one. */
      fileId: toHex(file.fileId),
      /** Appends since the file was last written in full. */
      appendCount: header.appendCount,
      /** When the file was last written (its last append, or when it was created), by the writer's clock. */
      writtenAt: new Date(header.modified || header.created),
      /** The reader features the file needs (spec 3.2), as the library's reader.readerFeatures. */
      readerFeatures: [...header.readerFeatures],
      access: access ? {
        isOwner: access.isOwner, ...(access.isOwner ? {} : { keyId: access.keyId }), online: access.online, expires: access.expires, partitionBy: table.partitionBy || null,
        visibleColumnGroups: groups.filter((group) => group.visible).map((group) => group.name),
        ...(ownLimit?.edit ? { edit: ownLimit.edit } : {}), ...(ownLimit?.lost ? { editLost: true } : {}), // what this key may send back (7.9.1)
      } : null,
      /**
       * The submission key (spec 7.8), as key text: lock the files you send back to the owner with it, for example
       * with JazminBrowser.write(rows, { columns, key: reader.submissionKey }). Null for files written before
       * submission keys existed, until the owner's next rewrite.
       */
      submissionKey: access?.submission ?? null,
      package: settings,
      /**
       * What this key may send back through the document now (spec 7.9.1): package.edit narrowed by the key's limit and,
       * when the document edits this table, by the columns the key sees; null when the document takes no changes.
       */
      edit,
      /** Another table of the same file (the file is not read again). */
      openTable: (tableName) => openTable(file, tableName, true),
      /**
       * Rows matching a filter (spec 9), chunk by chunk. options: { offset, limit, select, reverse } (reverse: last row
       * first, as fast as first first), and for long reads { signal, onProgress } (see count). Chunk statistics, the sort
       * order and indexes decide which chunks are read, as in the library.
       */
      find(filter, options) {
        return matches(filter, options);
      },
      /**
       * A page of rows as an array, in file order: { rows, total }. `total` counts every match (chunks whose every
       * row matches are counted without reading them); pass { total: false } to read only the page. { signal,
       * onProgress } as for count, for the search and then the count.
       */
      async query(filter, given = {}) {
        const { offset = 0, limit = 100, select, total = true, signal, onProgress, reverse = false } = rowBounds(given);
        const rows = [];
        for await (const row of matches(filter, { offset, limit, select, signal, onProgress, reverse })) rows.push(row);
        return total ? { rows, total: await this.count(filter, { signal, onProgress }) } : { rows };
      },
      /**
       * Column values as arrays, for charts and totals, as the library's columnArrays(): { rowCount, values, nulls }.
       * Numbers and dates (milliseconds) in a Float64Array, bools in a Uint8Array (1 = true), other types in plain
       * arrays. Null rows of typed arrays hold NaN (0 for bools), with their bit (i & 7 of byte i >> 3) set in
       * nulls[column]. Far less memory than an object per row: 200,000 rows of a date and an amount take 3.2 MB.
       */
      async columnArrays(filter, { select, offset, limit } = {}) {
        const names = select ?? visibleColumns.map((c) => c.name);
        const collectors = names.map((name) => columnCollector(visibleColumns.find((c) => c.name === name) ?? { name }));
        const positions = names.map((name) => columns.findIndex((c) => c?.name === name));
        let rowCount = 0;
        // Values go from the decoded columns straight into the arrays: no object per row.
        const sink = (values, from, to) => {
          for (let i = 0; i < positions.length; i++) collectors[i].add(values[positions[i]], from, to);
          rowCount += to - from;
        };
        for await (const _ of matches(filter, { select: names, offset, limit }, sink)); // eslint-disable-line no-unused-vars
        const values = {};
        const nulls = {};
        names.forEach((name, i) => {
          const column = collectors[i].finish();
          setField(values, name, column.values);
          if (column.nulls) setField(nulls, name, column.nulls);
        });
        return { rowCount, values, nulls };
      },
      /**
       * Rows matching a filter. When sorted indexes answer it exactly, their row count is the answer; otherwise chunks
       * whose every row matches are counted by their row count, without reading them. For long counts:
       * { onProgress(p) } is called after each chunk with p = { done, total, matches }: chunks done and to do, and
       * matches so far; { signal } (an AbortSignal) stops it, rejecting with the signal's reason (an AbortError).
       */
      async count(filter, { signal, onProgress } = {}) {
        signal?.throwIfAborted();
        if (!filter) return visibleRows;
        const match = compileFilter(filter, visibleColumns);
        const plan = planOf(filter, planColumnsList);
        const { runs, rowIds } = await route(plan);
        if (rowIds !== null && answeredExactly(plan)) return rowIds.filter((id) => !deletedSet.has(id)).length;
        // Only the filter's columns are decoded: nested ones with only the fields it reads.
        const { filterCols, filterWanted, types } = filterDecoding(plan, null);
        const probe = {};
        let n = 0;
        // Every chunk a count reads is read: a batch of the next ones (up to MERGE_SPAN bytes or PARALLEL_SECTIONS
        // chunks) is read together (readSections) and decoded a few at a time, then checked in order.
        const whole = runs.map(({ chunk }) => rowIds === null && mustMatch(plan, statsOf(chunk), chunk.rowCount));
        const groupsRead = groups.map((group) => group.visible && group.cols.length > 0 && group.cols.some((c) => filterWanted[c]));
        const partsOf = (r) => groupsRead.map((wanted, g) => (wanted ? runs[r].chunk.parts[g] : null));
        const ahead = new Map();
        let started = 0;
        const readAhead = () => {
          const batch = [];
          let bytes = 0;
          for (; started < runs.length && batch.length < PARALLEL_SECTIONS; started++) {
            if (whole[started]) continue;
            const length = partsOf(started).reduce((n, ref) => n + (ref?.length ?? 0), 0);
            if (batch.length && bytes + length > MERGE_SPAN) break;
            batch.push(started);
            bytes += length;
          }
          const stored = file.readSections(batch.flatMap(partsOf)).catch(() => []); // a read that fails is tried again by each chunk alone
          batch.forEach((r, b) => {
            const reading = stored.then((all) => file.gate(() => chunkColumns(runs[r].chunk, filterWanted, false, types, {
              raws: new Map(), stored: new Map(groupsRead.map((wanted, g) => [g, all[b * groupsRead.length + g] ?? null])), counted: false,
            })));
            reading.catch(() => {}); // a read left unused when the count stops or fails
            ahead.set(r, reading);
          });
        };
        for (let i = 0; i < runs.length; i++) {
          if (i) onProgress?.({ done: i, total: runs.length, matches: n });
          signal?.throwIfAborted();
          const { chunk, from, to } = runs[i];
          if (whole[i]) {
            n += liveRows(chunk);
            continue;
          }
          if (!ahead.has(i)) readAhead();
          const { values } = await ahead.get(i);
          ahead.delete(i);
          n += chunkHits(chunk, values, filterCols, match, probe, rowIds, from, to).length;
        }
        if (runs.length) onProgress?.({ done: runs.length, total: runs.length, matches: n });
        return n;
      },
      /**
       * What a read would cost, before it runs, as the library's estimate(): the chunks, rows and stored bytes find()
       * reads at most ({ chunks, rows, bytes }), and those count() reads ({ countChunks, countRows, countBytes }: 0 when
       * indexes or statistics answer it). From chunk directories, statistics and indexes only: no row is read.
       * { offset } as find()'s: leading chunks it skips whole are counted, not read.
       */
      /**
       * Checks every section of the file, not only those a query reads, as the library's verify(): { checkedBy,
       * sections, bytes, unusedBytes, publisherBytes }, or a JazminFormatError naming the first section that fails.
       * { quick: true } (a plain file): CRC-32s and envelopes only, without decompressing. Not for a shared file.
       */
      async verify({ quick = false } = {}) {
        if (typeof quick !== 'boolean') throw new JazminValidationError('verify: quick must be true or false');
        if (access) throw new JazminValidationError('A shared file is checked whole with its owner key, which browsers never hold');
        return verifyFile(file, files, quick);
      },
      async estimate(filter, given = {}) {
        const { offset = 0 } = rowBounds(given);
        if (filter) compileFilter(filter, visibleColumns);
        const plan = planOf(filter, planColumnsList);
        const { runs, rowIds } = await route(plan);
        const counted = !plan || (rowIds !== null && answeredExactly(plan)); // count() needs no chunk
        const whole = (chunk) => !plan || mustMatch(plan, statsOf(chunk), chunk.rowCount);
        const result = { chunks: 0, rows: 0, bytes: 0, countChunks: 0, countRows: 0, countBytes: 0 };
        let skipped = 0;
        for (const { chunk, from, to } of runs) {
          const live = liveRows(chunk);
          const rows = rowIds === null ? live : to - from;
          const first = chunk.parts[0];
          const last = chunk.parts[chunk.parts.length - 1];
          const length = last.offset + last.length - first.offset;
          if (!result.chunks && rowIds === null && offset - skipped >= live && whole(chunk)) skipped += live;
          else {
            result.chunks++;
            result.rows += rows;
            result.bytes += length;
          }
          if (!counted && !(rowIds === null && whole(chunk))) {
            result.countChunks++;
            result.countRows += rows;
            result.countBytes += length;
          }
        }
        return result;
      },
      /**
       * How a filter executes, as the library reports it: { strategy: 'index', candidateRows } or { strategy: 'scan',
       * chunks, chunksSkipped }. With { analyze: true } (and any find() options) it also runs the query and reports
       * rows, bytesRead, chunksRead, indexPagesRead, columnsDecoded and ms. Statistics and indexes already loaded are
       * not read again: analyze on a freshly opened reader to see a query's full cost.
       */
      async explain(filter, { analyze = false, ...options } = {}) {
        if (filter) compileFilter(filter, visibleColumns);
        const describe = async () => {
          const { runs, rowIds } = await route(planOf(filter, planColumnsList));
          return rowIds ? { strategy: 'index', candidateRows: rowIds.length } : { strategy: 'scan', chunks: chunks.length, chunksSkipped: chunks.length - runs.length };
        };
        if (!analyze) return describe();
        const cost = { rows: 0, bytesRead: 0, chunksRead: 0, indexPagesRead: 0, columnsDecoded: 0, ms: 0 };
        const start = performance.now();
        file.cost = cost;
        try {
          for await (const _ of matches(filter, options)) cost.rows++;
        } finally {
          file.cost = null;
        }
        cost.ms = performance.now() - start;
        return { ...(await describe()), ...cost };
      },
      /**
       * Saved export shapes this key can use, by name: [{ name, description?, default?, table?, shape }] (groups too in
       * files that aren't shared), as the library's reader.shapes. Shapes that use a column this key can't see are left
       * out. Use one by name: JazminBrowser.toJSON(reader, { shape: name }).
       */
      async shapes() {
        if (!shapeList) {
          const { shapes } = await files();
          if (shapes.size === 0) return []; // none saved: nothing to check (nor the shapes add-on to load)
          const first = header.tables[0].name;
          const columns = new Map([[table.name, visibleColumns]]);
          for (const s of shapes.values()) {
            for (const name of [s.table ?? first, ...addOn('shapes').shapeTables(s.shape)]) {
              if (!columns.has(name) && header.tables.some((t) => t.name === name)) columns.set(name, (await openTable(file, name)).columns);
            }
          }
          shapeList = [...shapes.values()].filter((s) => {
            const own = columns.get(s.table ?? first);
            if (!own) return false;
            try {
              addOn('shapes').compileShape(own, s.shape, (name) => columns.get(name));
              return true;
            } catch {
              return false;
            }
          }).sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
        }
        return JSON.parse(JSON.stringify(shapeList));
      },
      /**
       * Embedded files this key can see: [{ path, type, size, sha256, actions?, lock?, page? }] (lock: { id, kind, unlocked };
       * page: a page of the document only some keys know of, spec 6.8).
       */
      async files() {
        const index = await files();
        const { entries, contents } = index;
        return [...entries.values()].map((e) => {
          const c = contents.get(e.content);
          return {
            path: e.path, type: e.type, size: c.size, sha256: c.sha256, ...(e.actions ? { actions: JSON.parse(JSON.stringify(e.actions)) } : {}),
            ...(c.lock !== undefined ? { lock: lockInfo(index, c.lock) } : {}), ...(e.page ? { page: JSON.parse(JSON.stringify(e.page)) } : {}),
          };
        }).sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
      },
      /** Locks of the stored files and masked columns this key can see (spec 6.8.1, 7.6.8): [{ id, kind, unlocked, keyService? }]. */
      async locks() {
        const index = await files();
        return [...new Set([...index.locks.keys(), ...(access?.masks.locks.keys() ?? [])])].sort().map((id) => lockInfo(index, id));
      },
      /**
       * Masked columns of this table (spec 7.6.8): [{ column, type, group, lock: { id, kind, unlocked, keyService? },
       * shown?, unmasked?, at }], as the library's reader.masked. Until its lock is unlocked a masked column isn't in
       * `columns`. `shown` names the column with what its values show; `unmasked`, the column with its values in the rows
       * that aren't masked; `at`, where the column is (or will be, once unlocked) in `columns`, for viewers that show a
       * masked column in its place.
       */
      async masked() {
        if (!access) return [];
        const known = await files();
        return [...access.masks.groups].filter(([, e]) => e.column.table === index).sort(([, a], [, b]) => a.column.position - b.column.position)
          .map(([group, e]) => ({
            column: e.column.name, type: e.column.type, group, lock: lockInfo(known, e.lock),
            ...(e.column.shown ? { shown: e.column.shown } : {}), ...(e.column.unmasked ? { unmasked: e.column.unmasked } : {}),
            at: columns.slice(0, e.column.position).filter(Boolean).length,
          }));
      },
      /**
       * Opens a lock for as long as the file is open: { password }, { unlockToken } (jzf1-..., from the file owner's key
       * service), or both, as its kind needs. A wrong one throws JazminKeyError.
       */
      async unlock(id, { password, unlockToken } = {}) {
        const { locks } = await files();
        const lock = lockRecord(locks, id);
        if (!lock) throw new JazminError(`No lock '${id}' is visible with this key`);
        if ((lock.kind !== 'online' && !password) || (lock.kind !== 'password' && !unlockToken)) throw new JazminError(`Lock '${id}' needs ${lockNeeds(lock.kind)}`);
        if (file.unlocked.has(id)) return;
        if (lock.kind !== 'online' && !(Number.isInteger(lock.iterations) && lock.iterations >= MIN_KDF_ITERATIONS && lock.iterations <= MAX_KDF_ITERATIONS)) {
          throw new JazminFormatError(`Lock '${id}' has an iteration count outside ${MIN_KDF_ITERATIONS} to ${MAX_KDF_ITERATIONS}`);
        }
        const secret = lock.kind === 'password' ? null : await parseFileUnlockToken(unlockToken);
        const key = await lockKey(lock, password, secret);
        // Checked by opening what it seals: a stored file's key, or a masked column group's secret (spec 7.6.8).
        const masked = [...(access?.masks.groups ?? [])].filter(([, e]) => e.lock === id);
        const [contentId, sealed] = lock.keys.entries().next().value ?? [];
        if (sealed === undefined && !masked.length) throw new JazminFormatError(`Lock '${id}' has no sealed keys`);
        const opened = new Map();
        try {
          if (sealed !== undefined) await decrypt(key, base64ToBytes(sealed), sealAad(id, contentId));
          for (const [group, e] of masked) opened.set(group, await decrypt(key, base64ToBytes(e.sealed), groupAad(id, group)));
        } catch {
          const what = lock.kind === 'password' ? 'password' : lock.kind === 'online' ? 'unlock token' : 'password or unlock token';
          throw new JazminKeyError(`Wrong ${what} for lock '${id}'`);
        }
        file.unlocked.set(id, key);
        if (!opened.size) return;
        // The masked columns become columns the key sees: every table reader of the file is built again, in place.
        for (const [group, groupSecret] of opened) access.columns.set(group, groupSecret);
        for (const ref of [...file.readers]) {
          const reader = ref.deref();
          if (!reader) file.readers.delete(ref);
          else Object.assign(reader, await tableReader(file, reader.table));
        }
      },
      /** A whole embedded file, checked against its SHA-256. */
      async readFile(path) {
        const { entries, contents } = await files();
        const entry = entries.get(path);
        if (!entry) throw new JazminError(`No file '${path}' is visible with this key`);
        const content = contents.get(entry.content);
        const key = await contentKey(content, path);
        const parts = [];
        for (let b = 0; b < content.blocks.length; b++) parts.push(await block(content, b, key));
        const bytes = concat(...parts);
        if (toHex(await sha256(bytes)) !== content.sha256) throw new JazminFormatError(`File '${path}' does not match its SHA-256`);
        return bytes;
      },
      /** The embedded file as a Blob with its media type. */
      async fileBlob(path) {
        const { entries } = await files();
        const entry = entries.get(path);
        return new Blob([await this.readFile(path)], { type: entry ? entry.type : 'application/octet-stream' });
      },
    };
  }

  // ---- exports: JSON, CSV and XML text, as the library writes them (js/src/formats) ------------------------------

  const EXPORT_TYPES = { json: 'application/json', csv: 'text/csv', xml: 'application/xml' };
  const XML_NAME = /^[A-Za-z_][A-Za-z0-9_.-]*$/;
  const XML_UNWRITABLE = /[\x00-\x08\x0B\x0C\x0E-\x1F￾￿]/;

  function bytesToBase64(bytes) {
    if (typeof bytes.toBase64 === 'function') return bytes.toBase64();
    let bin = '';
    for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    return global.btoa(bin);
  }

  /** Text form of a non-null value, for CSV and XML (lists and objects, given their column definition, as JSON). */
  function exportText(type, value, column) {
    switch (type) {
      case 'datetime': return value.toISOString();
      case 'binary': return bytesToBase64(value);
      case 'json': return JSON.stringify(value);
      case 'list':
      case 'object': return exportNested(column, value);
      default: return String(value);
    }
  }

  /** JSON literal for a value (exact for int and decimal, which may exceed double precision). */
  function exportJson(type, value, column) {
    if (value === null || value === undefined) return 'null';
    switch (type) {
      case 'int':
      case 'decimal': return String(value);
      case 'float': return Number.isFinite(value) ? JSON.stringify(value) : 'null';
      case 'datetime': return JSON.stringify(value.toISOString());
      case 'binary': return JSON.stringify(bytesToBase64(value));
      case 'list':
      case 'object': return exportNested(column, value);
      default: return JSON.stringify(value);
    }
  }

  /** A list or object value as JSON: every field in position order, nulls written. */
  function exportNested(column, value) {
    if (value === null || value === undefined) return 'null';
    if (column.type === 'list') {
      let out = '[';
      for (let i = 0; i < value.length; i++) out += (i ? ',' : '') + exportJson(column.item.type, value[i], column.item);
      return `${out}]`;
    }
    if (column.type === 'object') {
      let out = '{';
      column.fields.forEach((f, i) => {
        out += `${i ? ',' : ''}${JSON.stringify(f.name)}:${exportJson(f.type, Object.hasOwn(value, f.name) ? value[f.name] : null, f)}`;
      });
      return `${out}}`;
    }
    return exportJson(column.type, value, column);
  }

  /**
   * The delimiter and the line end of CSV, as the library checks them (spec 10.2): a delimiter is one character that
   * is not a quote or a line end, a line end is CRLF, LF or CR, and one that is not given is a comma and CRLF.
   */
  function csvOptions(o) {
    const delimiter = o.delimiter ?? ',';
    const one = typeof delimiter === 'string' && delimiter !== '' && delimiter === String.fromCodePoint(delimiter.codePointAt(0))
      && !(delimiter.length === 1 && delimiter >= '\uD800' && delimiter <= '\uDFFF'); // half of a character is not one
    if (!one) throw new JazminValidationError('The CSV delimiter is one character');
    if (delimiter === '"' || delimiter === '\r' || delimiter === '\n') throw new JazminValidationError("The CSV delimiter can't be a quote or a line end");
    const newline = o.newline ?? '\r\n';
    if (newline !== '\r\n' && newline !== '\n' && newline !== '\r') throw new JazminValidationError('The line end of CSV is "\\r\\n", "\\n" or "\\r"');
    return { delimiter, newline };
  }

  const csvQuote = (text, delimiter) => (text === '' || /["\r\n]/.test(text) || text.includes(delimiter) || text.trim() !== text ? `"${text.replace(/"/g, '""')}"` : text);
  const XML_ESCAPED = /[&<>"\r]/;
  // A carriage return is written as a character reference: XML reads one that stands in the text as a line feed, so
  // it would not come back. In an attribute's value a tab and a line feed are read as spaces, so they are written so
  // too. (As js/src/formats/xml.js and js/src/shape.js write them.)
  function xmlEscape(text) {
    if (XML_UNWRITABLE.test(text)) throw new JazminValidationError('Value contains characters that XML 1.0 cannot represent');
    if (!XML_ESCAPED.test(text)) return text; // most values
    return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;').replace(/\r/g, '&#xD;');
  }
  const xmlAttribute = (text) => xmlEscape(text).replace(/\t/g, '&#x9;').replace(/\n/g, '&#xA;');
  // The name of the root element or of a row's, as the caller asks for it. It is written as it stands, so it has to be
  // a name, of the kind that is read (spec 10.3): other text would make a document that is not XML.
  function xmlElementName(asked, usual) {
    const name = asked ?? usual;
    if (typeof name !== 'string' || !XML_NAME.test(name)) throw new JazminValidationError(`'${String(name)}' is not a valid XML element name`);
    return name;
  }
  const xmlElement = (name) => (XML_NAME.test(name) && !/^xml/i.test(name)
    ? { open: `<${name}>`, close: `</${name}>` }
    : { open: `<field name="${xmlAttribute(name)}">`, close: '</field>' });

  /**
   * An export's text, piece by piece. options: { filter, select, offset, limit } as for find, the format's own
   * (json: pretty, omitNulls; csv: delimiter, newline; xml: root, row), and { signal, onProgress } for long exports.
   */
  /**
   * Masked columns (spec 7.6.8) as one column each, as viewers show them, for exports (the library's maskedView): null
   * when there are none. A row's value is its unmasked value when it has one, else its value when unlocked and revealed
   * (`reveal`: true, false, or the columns to reveal), else what it shows (its shown column, or •••• with none).
   */
  function maskedView(readerColumns, masks, select, reveal = true) {
    if (!masks.length) return null;
    const revealed = (m) => m.lock.unlocked && (reveal === true || (Array.isArray(reveal) && reveal.includes(m.column)));
    const apart = new Set(masks.flatMap((m) => [m.column, m.shown, m.unmasked]).filter(Boolean));
    const merged = (m) => {
      const own = readerColumns.find((c) => c.name === m.column);
      return revealed(m) && own ? own : { name: m.column, type: revealed(m) ? m.type : 'string', nullable: true };
    };
    const all = [];
    readerColumns.forEach((column, i) => {
      for (const m of masks) if (m.at === i) all.push(merged(m));
      if (!apart.has(column.name)) all.push(column);
    });
    for (const m of masks) if (m.at >= readerColumns.length) all.push(merged(m));
    const columns = select ? selectedColumns(all, select) : all;
    const shown = masks.filter((m) => columns.some((c) => c.name === m.column));
    const read = select ? [...new Set(columns.flatMap((c) => {
      const m = shown.find((x) => x.column === c.name);
      return m ? [m.lock.unlocked ? m.column : null, m.shown, m.unmasked].filter(Boolean) : [c.name];
    }))] : undefined;
    const text = (value) => (value instanceof Date ? value.toISOString() : String(value));
    const row = (r) => {
      const out = { ...r };
      for (const m of shown) {
        const open = m.unmasked ? r[m.unmasked] ?? null : null;
        const show = revealed(m);
        let value;
        if (open !== null) value = show ? open : text(open); // a row that isn't masked
        else if (show) value = r[m.column] ?? null;
        else if (m.lock.unlocked && (r[m.column] ?? null) === null) value = null;
        else if (m.shown) value = r[m.shown] ?? null;
        else value = '••••';
        out[m.column] = value;
      }
      return out;
    };
    return { columns, select: read, row };
  }

  // The columns an export or a view gives for `select`: those named, in the order asked; another name is refused.
  function selectedColumns(columns, select) {
    const chosen = select.map((name) => {
      const column = columns.find((c) => c.name === name);
      if (!column) throw new JazminValidationError(`Unknown column '${name}'`);
      return column;
    });
    selectedOnce(select);
    return chosen;
  }

  // `select` names a column once (spec 9.5), as in the library: named twice, a row would hold the column once and an
  // export would write it twice.
  function selectedOnce(select) {
    if (new Set(select).size === select.length) return;
    const twice = select.find((name, i) => select.indexOf(name) !== i);
    throw new JazminValidationError(`Column '${twice}' is in select more than once`);
  }

  async function* exportPieces(reader, format, options = {}) {
    if (!EXPORT_TYPES[format]) throw new JazminValidationError(`Unknown export format '${format}'`);
    const { filter, select, limit, offset, signal, onProgress, masked = 'merge', revealMasked = true, ...o } = options;
    if (masked !== 'merge' && masked !== 'raw') throw new JazminValidationError("masked is 'merge' (one column each, the default) or 'raw' (as stored)");
    const csv = format === 'csv' ? csvOptions(o) : null; // refused before the file is read
    const xml = format === 'xml' ? { root: xmlElementName(o.root, 'jazmin'), row: xmlElementName(o.row, 'row') } : null; // as well
    rowBounds(options);
    // Masked columns: one column each, as viewers show them, unless asked for as stored.
    const view = masked === 'merge' && typeof reader.masked === 'function' ? maskedView(reader.columns, await reader.masked(), select, revealMasked) : null;
    const columns = view ? view.columns : select ? selectedColumns(reader.columns, select) : reader.columns;
    const found = reader.find(filter, { select: view ? view.select : select, limit, offset, signal, onProgress });
    const rows = view ? (async function* () { for await (const r of found) yield view.row(r); }()) : found;
    if (format === 'csv') {
      const { delimiter, newline } = csv;
      yield columns.map((c) => csvQuote(c.name, delimiter)).join(delimiter) + newline;
      for await (const row of rows) {
        yield columns.map((c) => {
          const value = row[c.name] ?? null;
          return value === null ? '' : csvQuote(exportText(c.type, value, c), delimiter);
        }).join(delimiter) + newline;
      }
    } else if (format === 'xml') {
      const { root, row: rowName } = xml;
      const elements = columns.map((c) => xmlElement(c.name));
      yield `<?xml version="1.0" encoding="UTF-8"?>\n<${root}>\n`;
      for await (const row of rows) {
        let out = `  <${rowName}>`;
        columns.forEach((c, i) => {
          const value = row[c.name] ?? null;
          if (value !== null) out += elements[i].open + xmlEscape(exportText(c.type, value, c)) + elements[i].close;
        });
        yield `${out}</${rowName}>\n`;
      }
      yield `</${root}>\n`;
    } else {
      const names = columns.map((c) => JSON.stringify(c.name));
      const nl = o.pretty ? '\n' : '';
      const indent = o.pretty ? '  ' : '';
      const sep = o.pretty ? ': ' : ':';
      yield '[';
      let first = true;
      for await (const row of rows) {
        const fields = [];
        columns.forEach((c, i) => {
          const value = row[c.name] ?? null;
          if (value === null && o.omitNulls) return;
          fields.push(`${names[i]}${sep}${exportJson(c.type, value, c)}`);
        });
        yield `${first ? '' : ','}${nl}${indent}{${fields.join(o.pretty ? ', ' : ',')}}`;
        first = false;
      }
      yield `${first ? '' : nl}]`;
    }
  }

  /**
   * An export, its text given to `put` in pieces. With { shape } (docs/design/export-shapes.md), the shape decides the
   * structure: JSON or XML, filter and the format's options; select, offset and limit belong in the shape.
   */
  async function exportTo(reader, format, options, put) {
    const { shape, ...rest } = options ?? {};
    if (shape === undefined) {
      for await (const piece of exportPieces(reader, format, rest)) put(piece);
      return;
    }
    if (!EXPORT_TYPES[format]) throw new JazminValidationError(`Unknown export format '${format}'`);
    if (rest.select || rest.limit !== undefined || rest.offset !== undefined) throw new JazminValidationError('With a shape, use $rows/$limit in the shape instead of select, limit or offset');
    await addOn('shapes').writeShape(reader, shape, format, rest, put);
  }

  const ENOUGH = Symbol('jazmin.enough');

  /**
   * An export as one string: the library's toJSON / toCSV / toXML text. { maxLength }: stop once the text is that long
   * (a preview: the text is cut there, perhaps within a value).
   */
  async function exportString(reader, format, options) {
    const { maxLength, ...rest } = options ?? {};
    let out = '';
    if (maxLength === undefined) {
      await exportTo(reader, format, rest, (piece) => {
        out += piece;
      });
      return out;
    }
    const enough = new AbortController();
    const outer = rest.signal;
    if (outer?.aborted) enough.abort(outer.reason);
    else outer?.addEventListener('abort', () => enough.abort(outer.reason), { once: true });
    try {
      await exportTo(reader, format, { ...rest, signal: enough.signal }, (piece) => {
        out += piece;
        if (out.length >= maxLength) enough.abort(ENOUGH);
      });
    } catch (error) {
      if (error !== ENOUGH) throw error;
    }
    return out.slice(0, maxLength);
  }

  /** An export as a Blob of its media type, to save or download: built in pieces of about 1 MB, not one string. */
  async function exportBlob(reader, format, options) {
    const parts = [];
    let buffer = '';
    await exportTo(reader, format, options, (piece) => {
      buffer += piece;
      if (buffer.length >= 1 << 20) {
        parts.push(buffer);
        buffer = '';
      }
    });
    if (buffer) parts.push(buffer);
    return new Blob(parts, { type: EXPORT_TYPES[format] });
  }


  // ---- shared with the add-ons: errors and values the writer, shapes and queries all use ----------------------------

  class JazminValidationError extends JazminError {
    constructor(message) {
      super(message);
      this.name = 'JazminValidationError';
    }
  }

  const normalizeBigInt = (v) => (v >= -MAX_SAFE_BIG && v <= MAX_SAFE_BIG ? Number(v) : v);

  const MAX_SAFE_BIG = BigInt(Number.MAX_SAFE_INTEGER);

  function compareDecimalKeys(a, b) {
    const x = a.s < b.s ? a.m * 10n ** BigInt(b.s - a.s) : a.m;
    const y = b.s < a.s ? b.m * 10n ** BigInt(a.s - b.s) : b.m;
    return x < y ? -1 : x > y ? 1 : 0;
  }

  /** A decimal's key form: trailing zeros removed, compared numerically (12.5 and 12.50 are equal). */
  function decimalKeyOf(text) {
    let { m, s } = parseDecimalText(text, 'decimal');
    while (s > 0 && m % 10n === 0n) {
      m /= 10n;
      s--;
    }
    return { m, s };
  }

  function parseDecimalText(value, column) {
    const t = typeof value === 'number' ? String(value) : value;
    const match = typeof t === 'string' ? DECIMAL_TEXT.exec(t) : null;
    if (!match) throw validation(column, `expected a decimal string like '-12.50', got '${value}'`);
    const [, sign, whole, fraction = ''] = match;
    if (fraction.length > 255) throw validation(column, 'more than 255 digits after the point');
    const digits = (whole + fraction).replace(/^0+(?=\d)/, '');
    if (digits.length > 256) throw validation(column, 'more than 256 significant digits');
    const m = BigInt(digits);
    return { m: sign && m !== 0n ? -m : m, s: fraction.length };
  }

  const DECIMAL_TEXT = /^(-?)(\d+)(?:\.(\d+))?$/;

  const validation = (column, message) => new JazminValidationError(`Column '${column}': ${message}`);

  // ---- add-ons (jazmin-browser-shapes.js, -writer.js, -queries.js) ----------------------------------------------
  // The full jazmin-browser.js has them all; with jazmin-browser-core.js, those loaded after it. The core reaches an
  // add-on only through these hooks, which the add-on fills.
  const hooks = {};

  function addOn(name) {
    const found = hooks[name];
    if (!found) throw new JazminError(`This needs jazmin-browser-${name}.js, loaded after jazmin-browser-core.js (or load the full jazmin-browser.js)`);
    return found;
  }

  const API_CORE = {
    open,
    openUrl,
    openScript,
    scriptBytes,
    toJSON: (reader, options) => exportString(reader, 'json', options),
    toCSV: (reader, options) => exportString(reader, 'csv', options),
    toXML: (reader, options) => exportString(reader, 'xml', options),
    exportBlob,
    compileFilter,
    base64ToBytes,
    JazminError,
    JazminFormatError,
    JazminKeyError,
    JazminFileLockedError,
    JazminFileChangedError,
    JazminUnlockRequiredError,
    JazminValidationError,
  };

  // ---- export shapes (docs/design/export-shapes.md): the library's js/src/shape.js, for this async reader ------------
  // The same templates, checks and output. Here the tables a shape links are opened before it is checked (openTable is
  // async), and linked rows are fetched for each batch of parents before the batch is written, so the writers stay
  // synchronous; the library may instead read a linked table in step with sorted parents. The output is the same.

  const SHAPE_ORDERED = new Set(['bool', 'int', 'float', 'string', 'datetime', 'decimal']);
  const SHAPE_SUMMABLE = new Set(['int', 'float', 'decimal']);
  const SHAPE_LIST_KEYS = new Set(['$rows', '$filter', '$groupBy', '$sort', '$limit', '$xmlItem']);
  const SHAPE_LINK_KEYS = new Set(['$from', '$on', ...SHAPE_LIST_KEYS]);
  const SHAPE_ONE_KEYS = new Set(['$from', '$on', '$one', '$filter']);
  const SHAPE_FLUSH = 64 * 1024;
  const SHAPE_BATCH_ROWS = 100_000; // rows held at a time when grouping an unsorted file with nested lists
  const SHAPE_LINK_BATCH = 10_000; // parents whose linked rows are fetched together (one query per link)
  const SHAPE_LINK_TABLE_ROWS = 100_000; // linked tables this small are read once and kept by key
  const shapeFail = (path, message) => new JazminValidationError(`Shape${path ? ` at ${path}` : ''}: ${message}`);
  const shapePath = (path, name) => (path ? `${path}.${name}` : name);

  /** Every table a shape links ($from, at any depth). */
  function shapeTables(shape, names = new Set()) {
    if (shape && typeof shape === 'object' && !Array.isArray(shape)) {
      if (typeof shape.$from === 'string') names.add(shape.$from);
      for (const value of Object.values(shape)) shapeTables(value, names);
    }
    return names;
  }

  /** A saved shape given by its name (reader.shapes()): the shape, and the reader of the table it reads. */
  async function resolveShape(reader, shape) {
    if (typeof shape !== 'string') return { reader, shape };
    const saved = (await reader.shapes()).find((s) => s.name === shape);
    if (!saved) throw new JazminValidationError(`No saved shape '${shape}' is visible with this key`);
    const table = saved.table ?? reader.tables[0];
    return { reader: table === reader.table ? reader : await reader.openTable(table), shape: saved.shape };
  }

  /** Readers of the tables a shape uses, by name: the reader's own, and those it links that the file has. */
  async function shapeReaders(reader, shape) {
    const readers = new Map([[reader.table, reader]]);
    for (const name of shapeTables(shape)) if (!readers.has(name) && reader.tables.includes(name)) readers.set(name, await reader.openTable(name));
    return readers;
  }

  /**
   * Checks a shape against the columns a reader can see (and those of the tables it links: columnsOf(name)) and
   * returns it compiled. Throws a JazminValidationError naming the place of the first mistake.
   */
  function compileShape(columns, shape, columnsOf) {
    const scopeOf = (cols, table) => ({ table, columns: cols, byName: new Map(cols.map((c, i) => [c.name, { ...c, index: i }])) });
    const column = (scope, name, path, allowed, what) => {
      if (typeof name !== 'string') throw shapeFail(path, `${what} must name a column`);
      const c = scope.byName.get(name);
      if (!c) throw shapeFail(path, `unknown or hidden column '${name}'${scope.table === null ? '' : ` in table '${scope.table}'`}`);
      if (allowed && !allowed.has(c.type)) throw shapeFail(path, `${what} is not supported on ${c.type} column '${name}'`);
      return c;
    };
    const filterOf = (scope, filter, path) => {
      if (filter === undefined || filter === null) return null;
      try {
        compileFilter(filter, scope.columns);
      } catch (error) {
        throw shapeFail(path, error.message.startsWith('Invalid filter: ') ? error.message : `Invalid filter: ${error.message}`);
      }
      return filter;
    };

    function listOptions(scope, value, path) {
      const groupBy = value.$groupBy === undefined ? null : (Array.isArray(value.$groupBy) ? value.$groupBy : [value.$groupBy])
        .map((name, i) => column(scope, name, shapePath(path, `$groupBy[${i}]`), SHAPE_ORDERED, 'grouping'));
      if (groupBy?.length === 0) throw shapeFail(path, '$groupBy needs at least one column');
      if (value.$sort !== undefined && !Array.isArray(value.$sort)) throw shapeFail(shapePath(path, '$sort'), 'must be an array of column names');
      const sort = (value.$sort ?? []).map((entry, i) => {
        const desc = typeof entry === 'string' && entry.startsWith('-');
        return { column: column(scope, desc ? entry.slice(1) : entry, shapePath(path, `$sort[${i}]`), SHAPE_ORDERED, 'sorting'), desc };
      });
      const limit = value.$limit;
      if (limit !== undefined && (!Number.isInteger(limit) || limit < 0)) throw shapeFail(shapePath(path, '$limit'), 'must be a non-negative integer');
      const xmlItem = value.$xmlItem ?? 'item';
      if (typeof xmlItem !== 'string' || !XML_NAME.test(xmlItem)) throw shapeFail(shapePath(path, '$xmlItem'), 'must be a valid XML element name');
      return { groupBy, sort, limit: limit ?? Infinity, xmlItem };
    }

    function link(scope, value, path, keys) {
      const one = '$one' in value;
      if (one === '$rows' in value) throw shapeFail(path, 'a link needs one of $rows or $one');
      for (const k of keys) if (!(one ? SHAPE_ONE_KEYS : SHAPE_LINK_KEYS).has(k)) throw shapeFail(path, `unknown option '${k}' ${one ? 'with $one' : 'in a linked list'}`);
      const table = value.$from;
      if (typeof table !== 'string') throw shapeFail(shapePath(path, '$from'), '$from must name a table');
      const cols = columnsOf(table);
      if (!cols) throw shapeFail(shapePath(path, '$from'), `unknown table '${table}'`);
      const linked = scopeOf(cols, table);
      const on = value.$on;
      if (on === null || typeof on !== 'object' || Array.isArray(on) || Object.keys(on).length === 0) {
        throw shapeFail(shapePath(path, '$on'), '$on needs at least one column pair, such as { "customer_id": "id" }');
      }
      const pairs = Object.entries(on).map(([childName, parentName]) => {
        const where = shapePath(path, `$on.${childName}`);
        const c = column(linked, childName, where, SHAPE_ORDERED, 'a link');
        const p = column(scope, parentName, where, SHAPE_ORDERED, 'a link');
        if (c.type !== p.type) throw shapeFail(where, `$on links ${c.type} column '${c.name}' to ${p.type} column '${p.name}': the types must match`);
        return { child: c, parent: p };
      });
      const base = { kind: 'link', table, columns: cols, on: pairs, where: filterOf(linked, value.$filter, shapePath(path, '$filter')), filter: null, one };
      if (one) return { ...base, groupBy: null, sort: [], limit: Infinity, xmlItem: 'item', item: node(linked, value.$one, shapePath(path || 'shape', '$one'), false) };
      const options = listOptions(linked, value, path);
      return { ...base, ...options, item: node(linked, value.$rows, `${path || 'shape'}[]`, !options.groupBy) };
    }

    function node(scope, value, path, inRow) {
      if (typeof value === 'string') return { kind: 'col', column: column(scope, value, path, null, 'a value') };
      if (value === null || typeof value === 'number' || typeof value === 'boolean') return { kind: 'lit', value };
      if (Array.isArray(value)) throw shapeFail(path, 'arrays are not templates; use { "$rows": ... } for a list');
      if (typeof value !== 'object') throw shapeFail(path, `unsupported value ${String(value)}`);
      const keys = Object.keys(value);
      const special = keys.filter((k) => k.startsWith('$'));
      if (special.length === 0) return { kind: 'obj', members: keys.map((k) => [k, node(scope, value[k], shapePath(path, k), inRow)]) };
      if (special.length !== keys.length) throw shapeFail(path, `'$' members cannot be mixed with other members (${keys.join(', ')})`);
      if ('$from' in value) return link(scope, value, path, keys);
      if ('$rows' in value) {
        if (inRow) throw shapeFail(path, 'a list inside a row list needs $groupBy on the outer list');
        for (const k of keys) if (!SHAPE_LIST_KEYS.has(k)) throw shapeFail(path, `unknown list option '${k}'`);
        const options = listOptions(scope, value, path);
        return { kind: 'list', filter: filterOf(scope, value.$filter, shapePath(path, '$filter')), ...options, item: node(scope, value.$rows, `${path || 'shape'}[]`, !options.groupBy) };
      }
      if (keys.length !== 1) throw shapeFail(path, `expected one '$' member, found ${keys.join(', ')}`);
      const [key] = keys;
      const arg = value[key];
      switch (key) {
        case '$value': return { kind: 'lit', value: arg };
        case '$meta':
          if (typeof arg !== 'string') throw shapeFail(path, '$meta must name a metadata member');
          return { kind: 'meta', key: arg };
        case '$count':
          if (inRow) throw shapeFail(path, 'aggregates need a set of rows (use $groupBy on the list)');
          if (arg !== true) throw shapeFail(path, '$count takes true');
          return { kind: 'agg', op: 'count', column: null };
        case '$sum': case '$min': case '$max':
          if (inRow) throw shapeFail(path, 'aggregates need a set of rows (use $groupBy on the list)');
          return { kind: 'agg', op: key.slice(1), column: column(scope, arg, shapePath(path, key), key === '$sum' ? SHAPE_SUMMABLE : SHAPE_ORDERED, key) };
        default: throw shapeFail(path, `unknown operator '${key}'`);
      }
    }

    if (shape === null || typeof shape !== 'object' || Array.isArray(shape)) throw shapeFail('', 'must be an object');
    return node(scopeOf(columns, null), shape, '', false);
  }

  /** Columns and aggregates a set-context template uses directly (not inside its lists). */
  function setNeeds(node, needs = { columns: new Map(), aggs: [] }) {
    switch (node.kind) {
      case 'col': needs.columns.set(node.column.name, node.column); break;
      case 'agg': needs.aggs.push(node); break;
      case 'obj': for (const [, member] of node.members) setNeeds(member, needs); break;
      case 'link': for (const { parent } of node.on) needs.columns.set(parent.name, parent); break;
      default: break;
    }
    return needs;
  }

  /** Columns a one-row template uses (links: the row's columns they are linked on). */
  function rowColumns(node, names = new Set()) {
    if (node.kind === 'col') names.add(node.column.name);
    else if (node.kind === 'obj') for (const [, member] of node.members) rowColumns(member, names);
    else if (node.kind === 'link') for (const { parent } of node.on) names.add(parent.name);
    return names;
  }

  /** Orders two non-null values of one column type (decimals by value). */
  const shapeCompare = (a, b, type) => compare(type, keyOf(type, a), keyOf(type, b));

  /** Sort comparison with nulls first (spec 5.3) and descending columns. */
  function shapeCompareBy(sort, valuesOf) {
    return (a, b) => {
      for (const { column, desc } of sort) {
        const x = valuesOf(a)[column.name] ?? null;
        const y = valuesOf(b)[column.name] ?? null;
        const c = x === null ? (y === null ? 0 : -1) : y === null ? 1 : shapeCompare(x, y, column.type);
        if (c !== 0) return desc ? -c : c;
      }
      return 0;
    };
  }

  /** Running aggregate of one column (sum, min, max) or of rows (count). */
  function shapeAccumulator({ op, column }) {
    let count = 0;
    let value = null;
    let scale = 0;
    return {
      add(row) {
        if (op === 'count') {
          count++;
          return;
        }
        const v = row[column.name];
        if (v === null || v === undefined || (typeof v === 'number' && Number.isNaN(v))) return;
        if (op === 'sum') {
          if (column.type === 'float') value = (value ?? 0) + v;
          else if (column.type === 'int') value = (value ?? 0n) + BigInt(v);
          else {
            const [, sign, whole, fraction = ''] = /^(-?)(\d+)(?:\.(\d+))?$/.exec(v);
            const digits = BigInt(`${sign}${whole}${fraction}`);
            if (value === null) value = 0n;
            if (fraction.length > scale) {
              value *= 10n ** BigInt(fraction.length - scale);
              scale = fraction.length;
            }
            value += digits * 10n ** BigInt(scale - fraction.length);
          }
        } else if (value === null || (op === 'min' ? shapeCompare(v, value, column.type) < 0 : shapeCompare(v, value, column.type) > 0)) {
          value = v;
        }
      },
      result() {
        if (op === 'count') return count;
        if (op !== 'sum' || value === null || column.type === 'float') return value;
        if (column.type === 'int') return normalizeBigInt(value);
        const negative = value < 0n;
        const digits = (negative ? -value : value).toString().padStart(scale + 1, '0');
        const text = scale ? `${digits.slice(0, -scale)}.${digits.slice(-scale)}` : digits;
        return negative ? `-${text}` : text;
      },
    };
  }

  const shapeTypeOf = (node) => (node.kind === 'col' ? node.column.type : node.kind === 'agg' ? (node.op === 'count' ? 'int' : node.column.type) : 'json');
  // A decimal by its value (spec 10.4: key parts are equal as in filters), so 1, 1.0 and 1.00 are one group.
  const groupPart = (v, type) => (v === null || v === undefined ? '\u0000' : v instanceof Date ? `d${v.getTime()}` : type === 'decimal' ? `decimal:${keyHash(type, keyOf(type, v))}` : `${typeof v}:${String(v)}`);
  const andFilters = (a, b) => (!a ? b ?? null : !b ? a : { and: [a, b] });

  class ShapeJsonSink {
    constructor(pretty, metadata) {
      this.out = '';
      this.pretty = pretty;
      this.metadata = metadata;
      this.stack = [];
      this.pendingKey = null;
    }

    #prefix() {
      const depth = this.stack.length;
      if (depth === 0) return '';
      const comma = this.stack[depth - 1] ? ',' : '';
      this.stack[depth - 1] = true;
      const indent = this.pretty ? `\n${'  '.repeat(depth)}` : '';
      const key = this.pendingKey === null ? '' : `${JSON.stringify(this.pendingKey)}${this.pretty ? ': ' : ':'}`;
      this.pendingKey = null;
      return comma + indent + key;
    }

    key(name) { this.pendingKey = name; }

    open(bracket) {
      this.out += this.#prefix() + bracket;
      this.stack.push(false);
    }

    close(bracket) {
      const wrote = this.stack.pop();
      this.out += (wrote && this.pretty ? `\n${'  '.repeat(this.stack.length)}` : '') + bracket;
    }

    startObject() { this.open('{'); }
    endObject() { this.close('}'); }
    startArray() { this.open('['); }
    endArray() { this.close(']'); }

    writer(node) {
      const text = this.#compiled(node);
      return (values, aggs) => {
        this.out += this.#prefix() + text(values, aggs);
      };
    }

    #compiled(node) {
      const depth = this.stack.length;
      const cache = (node.json ??= []);
      return (cache[depth] ??= shapeJson(node, depth, this.pretty, this.metadata, this.one));
    }

    write(node, values, aggs) {
      this.out += this.#prefix() + this.#compiled(node)(values, aggs);
    }

    end() { if (this.pretty) this.out += '\n'; }
  }

  class ShapeXmlSink {
    constructor(root, metadata) {
      this.out = '<?xml version="1.0" encoding="UTF-8"?>\n';
      this.root = root;
      this.metadata = metadata;
      this.stack = [];
      this.pendingKey = null;
    }

    #name() {
      const parent = this.stack[this.stack.length - 1];
      const name = this.stack.length === 0 ? this.root : this.pendingKey ?? parent?.item ?? 'item';
      this.pendingKey = null;
      return name;
    }

    #indent() { return '  '.repeat(this.stack.length); }

    key(name) { this.pendingKey = name; }

    startObject() {
      const tag = xmlElement(this.#name());
      this.out += `${this.#indent()}${tag.open}\n`;
      this.stack.push({ close: tag.close, item: null });
    }

    endObject() {
      const { close } = this.stack.pop();
      this.out += `${this.#indent()}${close}\n`;
    }

    startArray(item) {
      const tag = xmlElement(this.#name());
      this.out += `${this.#indent()}${tag.open}\n`;
      this.stack.push({ close: tag.close, item });
    }

    endArray() { this.endObject(); }

    writer(node) {
      const text = this.#compiled(node, this.#name());
      return (values, aggs) => {
        this.pendingKey = null;
        this.out += text(values, aggs);
      };
    }

    #compiled(node, name) {
      const depth = this.stack.length;
      const byDepth = (node.xml ??= []);
      const byName = (byDepth[depth] ??= new Map());
      let text = byName.get(name);
      if (!text) byName.set(name, (text = shapeXml(node, depth, xmlElement(name), this.metadata, this.one)));
      return text;
    }

    write(node, values, aggs) {
      this.out += this.#compiled(node, this.#name())(values, aggs);
    }

    end() {}
  }

  const SHAPE_JSON_TEXT = {
    int: String,
    decimal: String,
    float: (v) => (Number.isFinite(v) ? String(v) : 'null'),
    datetime: (v) => `"${v.toISOString()}"`,
    bool: (v) => (v ? 'true' : 'false'),
    binary: (v) => `"${bytesToBase64(v)}"`,
  };
  const shapeJsonText = (type, column) => {
    const text = type === 'list' || type === 'object' ? (v) => exportNested(column, v) : SHAPE_JSON_TEXT[type] ?? ((v) => JSON.stringify(v) ?? 'null');
    return (v) => (v === null || v === undefined ? 'null' : text(v));
  };

  /** (values, aggs) => JSON text of a template without lists, written where `depth` containers are open. */
  function shapeJson(node, depth, pretty, metadata, one) {
    switch (node.kind) {
      case 'col': {
        const text = shapeJsonText(node.column.type, node.column);
        const { name } = node.column;
        return (values) => text(values[name]);
      }
      case 'lit': {
        const text = shapeJsonText('json')(node.value);
        return () => text;
      }
      case 'meta': {
        const text = shapeJsonText('json')(metadata[node.key]);
        return () => text;
      }
      case 'agg': {
        const text = shapeJsonText(shapeTypeOf(node));
        return (values, aggs) => text(aggs.get(node));
      }
      case 'link': {
        const item = shapeJson(node.item, depth, pretty, metadata, one);
        return (values) => one(node, values, item, 'null');
      }
      case 'obj': {
        if (!node.members.length) return () => '{}';
        const indent = pretty ? `\n${'  '.repeat(depth + 1)}` : '';
        const colon = pretty ? ': ' : ':';
        const members = node.members.map(([name, member], i) => [`${i ? ',' : ''}${indent}${JSON.stringify(name)}${colon}`, shapeJson(member, depth + 1, pretty, metadata, one)]);
        const close = `${pretty ? `\n${'  '.repeat(depth)}` : ''}}`;
        return (values, aggs) => {
          let out = '{';
          for (const [prefix, text] of members) out += prefix + text(values, aggs);
          return out + close;
        };
      }
      default: throw new Error(`a ${node.kind} has no compiled form`);
    }
  }

  /** An XML element for a value; nulls and non-finite floats are left out. */
  function shapeXmlValue(type, v, indent, tag, column) {
    if (v === null || v === undefined || (type === 'float' && !Number.isFinite(v))) return '';
    const text = type === 'json' ? (typeof v === 'string' ? v : JSON.stringify(v)) : exportText(type, v, column);
    return `${indent}${tag.open}${xmlEscape(text)}${tag.close}\n`;
  }

  /** (values, aggs) => XML text of a template without lists: element `tag` where `depth` elements are open. */
  function shapeXml(node, depth, tag, metadata, one) {
    const indent = '  '.repeat(depth);
    switch (node.kind) {
      case 'col': {
        const { name, type } = node.column;
        return (values) => shapeXmlValue(type, values[name], indent, tag, node.column);
      }
      case 'lit': {
        const text = shapeXmlValue('json', node.value, indent, tag);
        return () => text;
      }
      case 'meta': {
        const text = shapeXmlValue('json', metadata[node.key], indent, tag);
        return () => text;
      }
      case 'agg': {
        const type = shapeTypeOf(node);
        return (values, aggs) => shapeXmlValue(type, aggs.get(node), indent, tag);
      }
      case 'link': {
        const item = shapeXml(node.item, depth, tag, metadata, one);
        return (values) => one(node, values, item, '');
      }
      case 'obj': {
        const members = node.members.map(([name, member]) => shapeXml(member, depth + 1, xmlElement(name), metadata, one));
        const open = `${indent}${tag.open}\n`;
        const close = `${indent}${tag.close}\n`;
        return (values, aggs) => {
          let out = open;
          for (const text of members) out += text(values, aggs);
          return out + close;
        };
      }
      default: throw new Error(`a ${node.kind} has no compiled form`);
    }
  }

  /** A map keyed by a link key: one column's value, or (several columns) an array of values, as nested maps. */
  class ShapeKeyMap {
    constructor(width) {
      this.width = width;
      this.map = new Map();
      this.size = 0;
    }

    #last(key, create) {
      let map = this.map;
      for (let i = 0; i < this.width - 1; i++) {
        let next = map.get(key[i]);
        if (next === undefined) {
          if (!create) return undefined;
          map.set(key[i], (next = new Map()));
        }
        map = next;
      }
      return map;
    }

    get(key) { return this.width === 1 ? this.map.get(key) : this.#last(key, false)?.get(key[this.width - 1]); }

    has(key) { return this.width === 1 ? this.map.has(key) : this.#last(key, false)?.has(key[this.width - 1]) ?? false; }

    set(key, value) {
      const map = this.width === 1 ? this.map : this.#last(key, true);
      const last = this.width === 1 ? key : key[this.width - 1];
      if (!map.has(last)) this.size++;
      map.set(last, value);
    }

    clear() {
      this.map.clear();
      this.size = 0;
    }
  }

  function shapeHasList(node) {
    if (node.kind === 'list') return true;
    if (node.kind === 'link') return !node.one || shapeHasList(node.item);
    return node.kind === 'obj' && node.members.some(([, member]) => shapeHasList(member));
  }

  function shapeMarkLists(node) {
    if (node.kind === 'obj') for (const [, member] of node.members) shapeMarkLists(member);
    if (node.kind === 'list' || node.kind === 'link') shapeMarkLists(node.item);
    node.lists = shapeHasList(node);
    return node;
  }

  /** The links a template's rows are the parents of: in its objects and its lists of the same rows, not inside links. */
  function shapeLinksIn(node, found = []) {
    if (node.kind === 'link') found.push(node);
    else if (node.kind === 'obj') for (const [, member] of node.members) shapeLinksIn(member, found);
    else if (node.kind === 'list') shapeLinksIn(node.item, found);
    return found;
  }

  /** Every column a template reads, including its lists' filters, groups and sorts (at any depth). */
  function shapeDeepColumns(node, columns, names = new Set()) {
    switch (node.kind) {
      case 'col': names.add(node.column.name); break;
      case 'agg': if (node.column) names.add(node.column.name); break;
      case 'obj': for (const [, member] of node.members) shapeDeepColumns(member, columns, names); break;
      case 'list': {
        if (node.filter) {
          (function collect(n) {
            if (n.kind === 'leaf' || n.kind === 'nested') names.add(n.column.name);
            else if (n.kind === 'not') collect(n.item);
            else n.items.forEach(collect);
          })(planOf(node.filter, columns));
        }
        for (const c of node.groupBy ?? []) names.add(c.name);
        for (const { column } of node.sort) names.add(column.name);
        shapeDeepColumns(node.item, columns, names);
        break;
      }
      case 'link': for (const { parent } of node.on) names.add(parent.name); break;
      default: break;
    }
    return names;
  }

  /**
   * Writes a shape's output for a reader (format 'json' or 'xml'): `write(text)` receives it in pieces of about 64 KiB.
   * options: filter (the whole export's), pretty (JSON), root (XML root element, default 'export'), signal.
   */
  async function writeShape(reader, shape, format, options, write) {
    const { filter = null, pretty = false, root = 'export', signal, onProgress } = options ?? {};
    if (format !== 'json' && format !== 'xml') throw new JazminValidationError(`Shapes export JSON or XML, not '${format}'`);
    ({ reader, shape } = await resolveShape(reader, shape));
    const readers = await shapeReaders(reader, shape);
    const compiled = shapeMarkLists(compileShape(reader.columns, shape, (name) => readers.get(name)?.columns));
    if (format === 'xml' && !XML_NAME.test(root)) throw new JazminValidationError(`'${root}' is not a valid XML element name`);
    if (filter) compileFilter(filter, reader.columns);
    const metadata = reader.metadata ?? {};
    const sink = format === 'json' ? new ShapeJsonSink(pretty, metadata) : new ShapeXmlSink(root, metadata);
    sink.one = oneText;
    const flush = () => {
      signal?.throwIfAborted();
      if (sink.out.length < SHAPE_FLUSH) return;
      write(sink.out);
      sink.out = '';
    };
    const sortedBy = reader.sortedBy ?? [];
    const anyColumn = reader.columns[0]?.name;
    const predicates = new WeakMap();
    const collect = async (rows) => {
      if (Array.isArray(rows)) return rows;
      const all = [];
      for await (const row of rows) all.push(row);
      return all;
    };

    // Rows come from the file (a query) or, inside a group with nested lists, from that group's rows held in memory.
    const fileSource = {
      inMemory: false,
      find: (where, names, limit = Infinity) => reader.find(where, { select: names.size ? [...names] : [anyColumn], limit, signal, onProgress }),
    };
    const memorySource = (rows, columns = reader.columns) => ({
      inMemory: true,
      find(where, _names, limit = Infinity) {
        if (!where) return limit < rows.length ? rows.slice(0, limit) : rows;
        let test = predicates.get(where);
        if (!test) predicates.set(where, (test = compileFilter(where, columns)));
        const found = [];
        for (const row of rows) {
          if (found.length >= limit) break;
          if (test(row)) found.push(row);
        }
        return found;
      },
    });

    /** First values and aggregates of a set, from rows (one pass; first values alone stop at the first row). */
    async function setValues(node, rows) {
      const needs = setNeeds(node);
      const accumulators = needs.aggs.map((a) => [a, shapeAccumulator(a)]);
      let first = null;
      for await (const row of rows) {
        first ??= row;
        if (!accumulators.length) break;
        for (const [, acc] of accumulators) acc.add(row);
      }
      return { first: first ?? {}, aggs: new Map(accumulators.map(([a, acc]) => [a, acc.result()])) };
    }

    // ---- links between tables ----

    let batching = 0;
    const NO_ROWS = [];
    const nullNode = shapeMarkLists({ kind: 'lit', value: null });
    const keyFor = (type, v) => {
      if (v === null || v === undefined) return null;
      const key = keyOf(type, v);
      return typeof key === 'number' && Number.isNaN(key) ? null : keyHash(type, key);
    };
    const keyOfPairs = (pairs, values, side) => {
      if (pairs.length === 1) return keyFor(pairs[0][side].type, values[pairs[0][side].name]);
      const parts = new Array(pairs.length);
      for (let i = 0; i < pairs.length; i++) {
        const key = keyFor(pairs[i][side].type, values[pairs[i][side].name]);
        if (key === null) return null;
        parts[i] = key;
      }
      return parts;
    };

    /** Readies a link once: its table's reader, the columns read, and (a small table) every row, kept by key. */
    async function prepare(link) {
      if (link.reader) return link;
      link.reader = readers.get(link.table);
      const names = shapeDeepColumns(link.item, link.columns, new Set(link.on.map((p) => p.child.name)));
      for (const c of link.groupBy ?? []) names.add(c.name);
      for (const { column } of link.sort) names.add(column.name);
      link.select = [...names];
      link.nested = shapeLinksIn(link.item);
      link.cache = new ShapeKeyMap(link.on.length);
      if (link.reader.rowCount <= SHAPE_LINK_TABLE_ROWS) {
        const held = new ShapeKeyMap(link.on.length);
        for await (const row of link.reader.find(link.where, { select: link.select, signal })) {
          const key = keyOfPairs(link.on, row, 'child');
          if (key === null) continue;
          const rows = held.get(key);
          if (rows) rows.push(row);
          else held.set(key, [row]);
        }
        link.held = held;
      }
      return link;
    }

    /** Fetches the rows linked to these parents (one query), then their own links' rows; kept in each link's cache. */
    async function prefetch(link, parents) {
      await prepare(link);
      if (link.held && link.nested.length === 0) return;
      const want = new ShapeKeyMap(link.on.length);
      const wanted = [];
      for (const values of parents) {
        const key = keyOfPairs(link.on, values, 'parent');
        if (key === null || link.cache.has(key) || want.has(key)) continue;
        want.set(key, true);
        wanted.push([key, values]);
      }
      if (wanted.length === 0) return;
      let found = link.held;
      if (!found) {
        found = new ShapeKeyMap(link.on.length);
        const where = { and: link.on.map(({ child, parent }) => ({ [child.name]: { in: wanted.map(([, values]) => values[parent.name]) } })) };
        for await (const row of link.reader.find(andFilters(where, link.where), { select: link.select, signal })) {
          const key = keyOfPairs(link.on, row, 'child');
          if (key === null || !want.has(key)) continue;
          const rows = found.get(key);
          if (rows) rows.push(row);
          else found.set(key, [row]);
        }
      }
      const children = [];
      for (const [key] of wanted) {
        const rows = found.get(key) ?? NO_ROWS;
        link.cache.set(key, rows);
        if (link.nested.length) for (const row of rows) children.push(row);
      }
      for (const nested of link.nested) await prefetch(nested, children);
    }

    /** The rows linked to one parent: fetched already (ready, a batch, or the parent's link). */
    function linkedRows(link, values) {
      const key = keyOfPairs(link.on, values, 'parent');
      if (key === null) return NO_ROWS;
      if (link.held && link.nested.length === 0) return link.held.get(key) ?? NO_ROWS;
      const rows = link.cache.get(key);
      if (rows === undefined) throw new Error('JAZMIN shape: linked rows were not fetched');
      return rows;
    }

    /** Fetches what the links of a template without lists need for these values; returns the links it fetched for. */
    async function ready(node, values) {
      const fetched = [];
      for (const link of (node.readyLinks ??= shapeLinksIn(node))) {
        await prepare(link);
        if (link.held && link.nested.length === 0) continue;
        const key = keyOfPairs(link.on, values, 'parent');
        if (key === null || link.cache.has(key)) continue;
        await prefetch(link, [values]);
        fetched.push(link);
      }
      return fetched;
    }

    function release(links) {
      for (const link of links) {
        if (!link.held) link.texts?.clear();
        if (link.cache?.size) link.cache.clear();
        if (link.nested) release(link.nested);
      }
    }

    /** The text of a $one without lists for one parent: made once per key and place, then reused. */
    function oneText(link, values, item, nullText) {
      const key = keyOfPairs(link.on, values, 'parent');
      if (key === null) return nullText;
      const texts = (link.texts ??= new Map());
      let memo = texts.get(item);
      if (!memo) texts.set(item, (memo = new ShapeKeyMap(link.on.length)));
      let text = memo.get(key);
      if (text !== undefined) return text;
      const rows = linkedRows(link, values);
      if (rows.length) {
        const needs = setNeeds(link.item);
        const accumulators = needs.aggs.map((a) => [a, shapeAccumulator(a)]);
        for (const row of rows) for (const [, acc] of accumulators) acc.add(row);
        text = item(rows[0], new Map(accumulators.map(([a, acc]) => [a, acc.result()])));
      } else {
        text = nullText;
      }
      memo.set(key, text);
      return text;
    }

    /** Writes a template without lists for these values: its links' rows fetched first. */
    async function writePlain(node, values, aggs) {
      const fetched = await ready(node, values);
      sink.write(node, values, aggs);
      if (batching === 0 && fetched.length) release(fetched);
      flush();
    }

    async function emitLink(node, ctx) {
      const top = batching === 0;
      if (top) batching++;
      try {
        const values = ctx.row ?? ctx.first;
        await prepare(node);
        const key = keyOfPairs(node.on, values, 'parent');
        if (key !== null && !(node.held && node.nested.length === 0) && !node.cache.has(key)) await prefetch(node, [values]);
        const rows = linkedRows(node, values);
        const linked = { source: memorySource(rows, node.columns), filter: null, columns: node.columns };
        if (node.one) {
          if (rows.length) await emit(node.item, { ...linked, ...(await setValues(node.item, rows)) });
          else sink.write(nullNode);
        } else {
          sink.startArray(node.xmlItem);
          await (node.groupBy ? emitGroups(node, linked) : emitRows(node, linked));
          sink.endArray();
        }
      } finally {
        if (top) {
          release([node]);
          batching--;
        }
      }
    }

    async function scanSet(node, source, where) {
      const needs = setNeeds(node);
      if (!needs.columns.size && !needs.aggs.length) return { source, filter: where, first: {}, aggs: new Map() };
      const names = new Set([...needs.columns.keys(), ...needs.aggs.filter((a) => a.column).map((a) => a.column.name)]);
      return { source, filter: where, ...(await setValues(node, source.find(where, names, needs.aggs.length ? Infinity : 1))) };
    }

    async function emit(node, ctx) {
      if (!node.lists) {
        await writePlain(node, ctx.row ?? ctx.first, ctx.aggs);
        return;
      }
      switch (node.kind) {
        case 'obj': {
          const values = ctx.row ?? ctx.first;
          sink.startObject();
          for (const [name, member] of node.members) {
            sink.key(name);
            if (!member.lists) {
              const fetched = await ready(member, values);
              sink.key(name); // ready() may have read: the key is set again for the write
              sink.write(member, values, ctx.aggs);
              if (batching === 0 && fetched.length) release(fetched);
            } else {
              await emit(member, ctx);
            }
          }
          sink.endObject();
          break;
        }
        case 'list':
          sink.startArray(node.xmlItem);
          await (node.groupBy ? emitGroups(node, ctx) : emitRows(node, ctx));
          sink.endArray();
          break;
        case 'link': await emitLink(node, ctx); break;
        default: throw new Error(`unknown node ${node.kind}`);
      }
      flush();
    }

    async function emitRows(node, ctx) {
      if (!node.names) {
        node.names = rowColumns(node.item);
        for (const { column } of node.sort) node.names.add(column.name);
      }
      const { names } = node;
      const where = andFilters(ctx.filter, node.filter);
      const rows = node.sort.length
        ? (await collect(ctx.source.find(where, names))).slice().sort(shapeCompareBy(node.sort, (r) => r)).slice(0, node.limit)
        : ctx.source.find(where, names, node.limit);
      const links = (node.itemLinks ??= shapeLinksIn(node.item));
      if (links.length && batching === 0) {
        // Rows with links: written in batches, each batch's linked rows fetched together (one query per link).
        batching++;
        try {
          let batch = [];
          const writeBatch = async () => {
            for (const link of links) await prefetch(link, batch);
            for (const row of batch) await emit(node.item, { row });
            release(links);
            batch = [];
          };
          for await (const row of rows) {
            batch.push(row);
            if (batch.length >= SHAPE_LINK_BATCH) await writeBatch();
          }
          if (batch.length) await writeBatch();
        } finally {
          batching--;
        }
        return;
      }
      if (node.item.lists) {
        for await (const row of rows) await emit(node.item, { row });
        return;
      }
      if (links.length) {
        for await (const row of rows) await emit(node.item, { row }); // their links' rows: fetched for each row if needed
        return;
      }
      const writer = sink.writer(node.item);
      for await (const row of rows) {
        writer(row);
        flush();
      }
    }

    async function emitGroup(node, rows) {
      await emit(node.item, { source: memorySource(rows), filter: null, ...(await setValues(node.item, rows)) });
    }

    async function emitGroups(node, ctx) {
      const where = andFilters(ctx.filter, node.filter);
      const single = node.groupBy.length === 1 ? node.groupBy[0] : null;
      const keyOfRow = single ? (row) => groupPart(row[single.name], single.type) : (row) => node.groupBy.map((c) => groupPart(row[c.name], c.type)).join('\u0001');
      const contiguous = !ctx.source.inMemory && !node.sort.length && node.groupBy.every((c) => sortedBy.slice(0, node.groupBy.length).includes(c.name));

      if (!shapeHasList(node.item)) {
        const needs = setNeeds(node.item);
        const names = new Set([...node.groupBy.map((c) => c.name), ...needs.columns.keys(), ...node.sort.map((s) => s.column.name)]);
        for (const a of needs.aggs) if (a.column) names.add(a.column.name);
        const start = (row) => ({ first: row, accumulators: needs.aggs.map((a) => [a, shapeAccumulator(a)]) });
        const writeGroup = (group) => emit(node.item, { first: group.first, aggs: new Map(group.accumulators.map(([a, acc]) => [a, acc.result()])) });
        const groups = new Map();
        let current = null;
        let currentKey = null;
        let written = 0;
        for await (const row of ctx.source.find(where, names)) {
          const key = keyOfRow(row);
          let group;
          if (contiguous) {
            if (key !== currentKey) {
              if (current) {
                await writeGroup(current);
                if (++written >= node.limit) return;
              }
              current = start(row);
              currentKey = key;
            }
            group = current;
          } else {
            group = groups.get(key);
            if (!group) groups.set(key, (group = start(row)));
          }
          for (const [, acc] of group.accumulators) acc.add(row);
        }
        if (contiguous) {
          if (current && written < node.limit) await writeGroup(current);
          return;
        }
        const all = [...groups.values()];
        if (node.sort.length) all.sort(shapeCompareBy(node.sort, (g) => g.first));
        for (const group of all.slice(0, node.limit)) await writeGroup(group);
        return;
      }

      const names = shapeDeepColumns(node.item, ctx.columns ?? reader.columns, new Set(node.groupBy.map((c) => c.name)));
      for (const { column } of node.sort) names.add(column.name);
      if (contiguous) {
        let rows = [];
        let currentKey = null;
        let written = 0;
        for await (const row of ctx.source.find(where, names)) {
          const key = keyOfRow(row);
          if (key !== currentKey && rows.length) {
            await emitGroup(node, rows);
            if (++written >= node.limit) return;
            rows = [];
          }
          currentKey = key;
          rows.push(row);
        }
        if (rows.length && written < node.limit) await emitGroup(node, rows);
        return;
      }
      if (ctx.source.inMemory) {
        const groups = new Map();
        for (const row of ctx.source.find(where, names)) {
          const key = keyOfRow(row);
          const rows = groups.get(key);
          if (rows) rows.push(row);
          else groups.set(key, [row]);
        }
        const all = [...groups.values()];
        if (node.sort.length) all.sort(shapeCompareBy(node.sort, (rows) => rows[0]));
        for (const rows of all.slice(0, node.limit)) await emitGroup(node, rows);
        return;
      }
      // Unsorted file: find the groups (order, sizes), then collect their rows in bounded batches, one pass per batch.
      const keyNames = new Set([...node.groupBy.map((c) => c.name), ...node.sort.map((s) => s.column.name)]);
      const found = new Map();
      for await (const row of ctx.source.find(where, keyNames)) {
        const key = keyOfRow(row);
        const group = found.get(key);
        if (group) group.count++;
        else found.set(key, { key, first: row, count: 1 });
      }
      let order = [...found.values()];
      if (node.sort.length) order.sort(shapeCompareBy(node.sort, (g) => g.first));
      order = order.slice(0, node.limit);
      for (let start = 0; start < order.length;) {
        const batch = new Map();
        let held = 0;
        for (; start < order.length && (batch.size === 0 || held + order[start].count <= SHAPE_BATCH_ROWS); start++) {
          batch.set(order[start].key, []);
          held += order[start].count;
        }
        for await (const row of ctx.source.find(where, names)) batch.get(keyOfRow(row))?.push(row);
        for (const rows of batch.values()) await emitGroup(node, rows);
      }
    }

    await emit(compiled, await scanSet(compiled, fileSource, filter));
    sink.end();
    if (sink.out) write(sink.out);
    sink.out = '';
  }

  const SHAPE_JSON_TYPES = {
    bool: { type: 'boolean' },
    int: { type: 'integer' },
    float: { type: 'number' },
    decimal: { type: 'number' },
    string: { type: 'string' },
    datetime: { type: 'string', format: 'date-time' },
    binary: { type: 'string', contentEncoding: 'base64' },
    json: {},
  };

  function shapeColumnSchema(column) {
    const part = (c) => (c.nullable || c.type === 'float' ? shapeNullable(shapeColumnSchema(c)) : shapeColumnSchema(c));
    if (column.type === 'list') return { type: 'array', items: part(column.item) };
    if (column.type === 'object') {
      return { type: 'object', properties: Object.fromEntries(column.fields.map((f) => [f.name, part(f)])), required: column.fields.map((f) => f.name), additionalProperties: false };
    }
    return { ...SHAPE_JSON_TYPES[column.type] };
  }

  const shapeNullable = (schema) => (schema.type ? { ...schema, type: [schema.type, 'null'] } : schema);

  /** A JSON Schema (draft 2020-12) describing the shape's JSON output for this reader: the library's shapeSchema. */
  async function shapeSchema(reader, shape) {
    ({ reader, shape } = await resolveShape(reader, shape));
    const readers = await shapeReaders(reader, shape);
    const compiled = compileShape(reader.columns, shape, (name) => readers.get(name)?.columns);
    function schema(node, mayBeEmpty) {
      switch (node.kind) {
        case 'col': {
          const s = shapeColumnSchema(node.column);
          return node.column.nullable || mayBeEmpty || node.column.type === 'float' ? shapeNullable(s) : s;
        }
        case 'lit': return { const: node.value };
        case 'meta': return {};
        case 'agg': return node.op === 'count' ? { type: 'integer', minimum: 0 } : shapeNullable(SHAPE_JSON_TYPES[node.column.type]);
        case 'obj': return {
          type: 'object',
          properties: Object.fromEntries(node.members.map(([name, member]) => [name, schema(member, mayBeEmpty)])),
          required: node.members.map(([name]) => name),
          additionalProperties: false,
        };
        case 'list': return { type: 'array', items: schema(node.item, false) };
        case 'link': return node.one ? shapeNullable(schema(node.item, false)) : { type: 'array', items: schema(node.item, false) };
        default: throw new Error(`unknown node ${node.kind}`);
      }
    }
    return { $schema: 'https://json-schema.org/draft/2020-12/schema', ...schema(compiled, true) };
  }

  hooks.shapes = { compileShape, shapeTables, writeShape };

  const API_SHAPES = { shapeSchema };

  // ---- writing: files with one key, a password or no key ------------------------------------------------------
  // The library's writer (js/src/writer.js and the modules it uses) for this subset, on the browser's own crypto
  // (WebCrypto) and compression (CompressionStream). Shared files are never written in a browser: their master key
  // must stay off web pages (docs/design/browser-writer.md). CI checks this writer writes the same bytes as the
  // library for the same rows, options and random bytes.

  const MAGIC = utf8.encode('JZM1');
  const WRITE_DEFAULTS = { chunkRows: 4096, chunkBytes: 1024 * 1024, codec: 'deflate', kdfIterations: 600000 };
  const WRITE_OPTIONS = new Set(['columns', 'metadata', 'codec', 'chunkRows', 'chunkBytes', 'key', 'password', 'kdfIterations', 'now', 'files']);
  const NOT_IN_BROWSERS = {
    access: "Shared (access-controlled) files are written only by the owner's own service: their master key must stay off web pages",
    tables: 'Several tables are not written in browsers yet',
    package: 'Viewer package settings are not written in browsers yet',
    sortedBy: 'sortedBy is not written in browsers yet',
    level: "Browsers compress at one level: leave out 'level'",
  };
  const TYPE_IDS = new Map(TYPE_NAMES.map((name, i) => [name, i]));
  const WRITE_TYPES = TYPE_NAMES.slice(1);
  const INT64_MIN = -(2n ** 63n);
  const INT64_MAX = 2n ** 63n - 1n;
  const MAX_WRITE_SCALE = 15;
  const MAX_STRING_STAT = 64;
  const TINY_SECTION = 256; // raw bytes below which catalog sections are stored uncompressed
  const FILE_BLOCK_SIZE = 256 * 1024; // raw bytes per stored block of an embedded file, as the library writes
  const MIME = {
    '.html': 'text/html', '.htm': 'text/html', '.css': 'text/css', '.js': 'text/javascript', '.mjs': 'text/javascript',
    '.json': 'application/json', '.txt': 'text/plain', '.csv': 'text/csv', '.xml': 'application/xml', '.svg': 'image/svg+xml',
    '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.gif': 'image/gif', '.webp': 'image/webp', '.ico': 'image/x-icon',
    '.woff2': 'font/woff2', '.woff': 'font/woff', '.ttf': 'font/ttf', '.otf': 'font/otf', '.pdf': 'application/pdf',
    '.mp4': 'video/mp4', '.webm': 'video/webm', '.mp3': 'audio/mpeg', '.ogg': 'audio/ogg', '.wav': 'audio/wav', '.zip': 'application/zip',
  };

  /** Secure random bytes: the browser's generator, never anything weaker. */
  function randomBytes(n) {
    if (typeof global.crypto?.getRandomValues !== 'function') throw new JazminError('This browser has no secure random generator (crypto.getRandomValues)');
    return global.crypto.getRandomValues(new Uint8Array(n));
  }

  /** A file to store (the library's fileSource): { path, content: Blob | File | Uint8Array | ArrayBuffer | string, type?, groups? }. */
  async function fileInput(entry) {
    if (entry === null || typeof entry !== 'object') throw new JazminValidationError('Each file must be an object { path, content }');
    const p = entry.path;
    if (typeof p !== 'string' || p.length === 0 || p.length > 1024) throw new JazminValidationError('A file path must be a string of 1 to 1024 characters');
    if (p.includes('\\') || p.split('/').some((segment) => segment === '' || segment === '.' || segment === '..')) {
      throw new JazminValidationError(`Invalid file path '${p}': use relative paths with '/' and no empty, '.' or '..' segments`);
    }
    const dot = p.lastIndexOf('.');
    const type = entry.type === undefined ? (dot > p.lastIndexOf('/') + 1 && MIME[p.slice(dot).toLowerCase()]) || 'application/octet-stream' : String(entry.type);
    let groups = ['*'];
    if (entry.groups !== undefined && entry.groups !== '*') {
      if (!Array.isArray(entry.groups) || entry.groups.length === 0) throw new JazminValidationError(`File '${p}': groups must be '*' or a non-empty array`);
      const names = [...new Set(entry.groups.map((g) => String(g)))];
      for (const g of names) if (g.length === 0 || g.length > 256) throw new JazminValidationError(`File '${p}': invalid group name '${g}'`);
      groups = names.includes('*') ? ['*'] : names.sort();
    }
    if (entry.file !== undefined) throw new JazminValidationError(`File '${p}': browsers have no file paths - pass the File or Blob as content`);
    if (entry.actions !== undefined) throw new JazminValidationError(`File '${p}': file actions are not written in browsers yet`);
    const c = entry.content;
    const bytes = typeof c === 'string' ? utf8.encode(c)
      : c instanceof Uint8Array ? c
        : ArrayBuffer.isView(c) ? new Uint8Array(c.buffer, c.byteOffset, c.byteLength)
          : c instanceof ArrayBuffer ? new Uint8Array(c)
            : typeof Blob !== 'undefined' && c instanceof Blob ? new Uint8Array(await c.arrayBuffer())
              : null;
    if (!bytes) throw new JazminValidationError(`File '${p}': content must be a Blob, File, Uint8Array, ArrayBuffer or string`);
    if (!subtle) throw new JazminError("Embedded files need the browser's built-in cryptography (crypto.subtle), which pages on plain http:// don't have");
    return { path: p, type, groups, bytes, sha256: toHex(await sha256(bytes)) };
  }

  /** A growable byte buffer: the library's ByteWriter. */
  class ByteWriter {
    constructor(size = 1024) {
      this.buf = new Uint8Array(size);
      this.length = 0;
    }

    ensure(extra) {
      const needed = this.length + extra;
      if (needed <= this.buf.length) return;
      let size = Math.max(this.buf.length * 2, 64);
      while (size < needed) size *= 2;
      const next = new Uint8Array(size);
      next.set(this.buf.subarray(0, this.length));
      this.buf = next;
    }

    byte(v) {
      this.ensure(1);
      this.buf[this.length++] = v;
    }

    bytes(src) {
      this.ensure(src.length);
      this.buf.set(src, this.length);
      this.length += src.length;
    }

    float64(v) {
      this.ensure(8);
      new DataView(this.buf.buffer).setFloat64(this.length, v, true);
      this.length += 8;
    }

    /** Unsigned LEB128 varint: a non-negative safe integer or BigInt. */
    varUint(value) {
      if (typeof value === 'bigint') {
        this.ensure(Math.ceil(value.toString(2).length / 7));
        while (value >= 0x80n) {
          this.buf[this.length++] = Number(value & 0x7fn) | 0x80;
          value >>= 7n;
        }
        this.buf[this.length++] = Number(value);
        return;
      }
      this.ensure(10);
      while (value >= 0x80) {
        this.buf[this.length++] = (value % 128) | 0x80;
        value = Math.floor(value / 128);
      }
      this.buf[this.length++] = value;
    }

    /** Signed varint (ZigZag, 64-bit range). */
    varInt(value) {
      if (typeof value === 'number' && Math.abs(value) < 2 ** 52) {
        this.varUint(value >= 0 ? value * 2 : -value * 2 - 1);
        return;
      }
      const big = BigInt(value);
      this.varUint(big >= 0n ? big << 1n : ((-big) << 1n) - 1n);
    }

    string(value) {
      const bytes = utf8.encode(value);
      this.varUint(bytes.length);
      this.bytes(bytes);
    }

    blob(value) {
      this.varUint(value.length);
      this.bytes(value);
    }

    result() {
      return this.buf.slice(0, this.length);
    }
  }

  /** One Protocol Buffers message (spec 6), as the library's ProtoWriter: fields holding their default are left out. */
  class ProtoWriter {
    constructor() {
      this.w = new ByteWriter(256);
    }

    tag(field, wire) {
      this.w.varUint(field * 8 + wire);
    }

    uint(field, value) {
      if (!value) return this;
      this.tag(field, 0);
      this.w.varUint(typeof value === 'boolean' ? 1 : value);
      return this;
    }

    int64(field, value) {
      if (!value) return this;
      this.tag(field, 0);
      this.w.varUint(value < 0 ? BigInt.asUintN(64, BigInt(value)) : value);
      return this;
    }

    bytes(field, value) {
      if (!value || value.length === 0) return this;
      return this.always(field, value);
    }

    string(field, value) {
      return value ? this.bytes(field, utf8.encode(value)) : this;
    }

    always(field, value) {
      const bytes = value instanceof ProtoWriter ? value.result() : value;
      this.tag(field, 2);
      this.w.varUint(bytes.length);
      this.w.bytes(bytes);
      return this;
    }

    message(field, build, always = false) {
      if (build === undefined || build === null) return this;
      const inner = new ProtoWriter();
      build(inner);
      if (inner.w.length === 0 && !always) return this;
      return this.always(field, inner);
    }

    packed(field, values) {
      if (!values || values.length === 0) return this;
      const inner = new ByteWriter(values.length * 2 + 8);
      for (const v of values) inner.varUint(v);
      this.tag(field, 2);
      this.w.varUint(inner.length);
      this.w.bytes(inner.result());
      return this;
    }

    result() {
      return this.w.result();
    }
  }

  // -- values (the library's types.js and decimal.js) --

  /** A decimal (text, or key form { m, s }): varint scale, then the integer as a zigzag varint (spec 5.1). */
  function writeDecimal(w, value) {
    const { m, s } = typeof value === 'string' ? parseDecimalText(value, 'decimal') : value;
    w.varUint(s);
    w.varUint(m >= 0n ? m << 1n : ((-m) << 1n) - 1n);
  }

  function dateMs(value, column) {
    let ms;
    if (value instanceof Date) ms = value.getTime();
    else if (typeof value === 'string') ms = Date.parse(value);
    else if (typeof value === 'number' && Number.isInteger(value)) ms = value;
    else throw validation(column, 'expected a Date, ISO-8601 string or epoch milliseconds');
    if (!Number.isFinite(ms)) throw validation(column, `invalid date '${value}'`);
    // The format holds only the proleptic Gregorian years 1 to 9999 (spec 5.1), which a JavaScript Date can exceed.
    if (ms < -62135596800000 || ms > 253402300799999) throw validation(column, 'the datetime is out of range');
    return ms;
  }

  /** A value in its stored form: datetime as milliseconds, decimals as canonical text, ints as numbers or BigInts. */
  function normalizeWriteValue(type, value, column) {
    if (value === null || value === undefined) return null;
    switch (type) {
      case 'bool':
        if (typeof value !== 'boolean') throw validation(column, `expected a boolean, got ${typeof value}`);
        return value;
      case 'int': {
        let v = value;
        if (typeof v === 'number') {
          if (!Number.isInteger(v)) throw validation(column, `expected an integer, got ${v}`);
          if (Number.isSafeInteger(v)) return v;
          v = BigInt(v);
        }
        if (typeof v !== 'bigint') throw validation(column, `expected an integer, got ${typeof value}`);
        if (v < INT64_MIN || v > INT64_MAX) throw validation(column, 'integer is outside the 64-bit range');
        return normalizeBigInt(v);
      }
      case 'float':
        if (typeof value !== 'number') throw validation(column, `expected a number, got ${typeof value}`);
        return value;
      case 'decimal': {
        const { m, s } = parseDecimalText(value, column);
        return formatDecimal(m, s);
      }
      case 'string':
        if (typeof value !== 'string') throw validation(column, `expected a string, got ${typeof value}`);
        return value;
      case 'datetime':
        return dateMs(value, column);
      case 'binary':
        if (!(value instanceof Uint8Array)) throw validation(column, 'expected a Uint8Array');
        return value;
      case 'json':
        if (JSON.stringify(value) === undefined) throw validation(column, 'value is not JSON-serialisable');
        return value;
      default:
        throw validation(column, `unknown type '${type}'`);
    }
  }

  const BASE64 = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;
  const NON_FINITE = new Map([['NaN', NaN], ['Infinity', Infinity], ['-Infinity', -Infinity]]);

  /**
   * A list or object value (spec 5.4) in stored form, checked part by part before the row is kept: a list as an array
   * of its items, an object as an array of its fields' values (in field order). Leaves are stored as columns of their
   * types are, and also taken in JSON forms: base64 text for binary, "NaN" / "Infinity" / "-Infinity" for floats.
   */
  function normalizeNested(column, value, path) {
    if (value === null || value === undefined) return null;
    if (column.type === 'list') {
      if (!Array.isArray(value)) throw validation(path, `expected a list (an array), got ${typeof value}`);
      return Array.from(value, (item) => normalizePart(column.item, item, `${path}[]`));
    }
    if (typeof value !== 'object' || Array.isArray(value) || value instanceof Date || ArrayBuffer.isView(value)) {
      throw validation(path, `expected an object, got ${Array.isArray(value) ? 'an array' : typeof value}`);
    }
    const names = new Set(column.fields.map((f) => f.name));
    for (const name of Object.keys(value)) if (!names.has(name)) throw validation(path, `'${name}' is not one of its fields`);
    return column.fields.map((f) => normalizePart(f, Object.hasOwn(value, f.name) ? value[f.name] : undefined, `${path}.${f.name}`));
  }

  function normalizePart(column, value, path) {
    if (value === null || value === undefined) {
      if (!column.nullable) throw new JazminValidationError(`Column '${path}' is not nullable`);
      return null;
    }
    if (isNested(column.type)) return normalizeNested(column, value, path);
    if (column.type === 'binary' && typeof value === 'string') {
      if (!BASE64.test(value)) throw validation(path, 'expected binary data or base64 text');
      return base64ToBytes(value);
    }
    if (column.type === 'float' && typeof value === 'string' && NON_FINITE.has(value)) return NON_FINITE.get(value);
    const v = normalizeWriteValue(column.type, value, path);
    return column.type === 'json' ? JSON.stringify(v) : v;
  }

  /** Approximate stored size of a list's or object's stored form. */
  function nestedSize(v) {
    if (v === null) return 0;
    if (Array.isArray(v)) return v.reduce((n, x) => n + nestedSize(x), 0); // leaves only, as the library counts
    return typeof v === 'string' ? v.length + 1 : v instanceof Uint8Array ? v.length + 2 : 5;
  }

  /** Approximate stored size of a value, to cap chunks at chunkBytes (as the library). */
  function estimateSize(type, v) {
    if (v === null) return 0;
    switch (type) {
      case 'list':
      case 'object': return nestedSize(v);
      case 'decimal':
      case 'string':
      case 'json': return v.length + 1;
      case 'binary': return v.length + 2;
      case 'float': return 8;
      case 'bool': return 1;
      default: return 5;
    }
  }

  // -- columnar chunks (the library's encodeColumnar) --

  function varIntSize(v) {
    if (typeof v === 'bigint') {
      let z = v >= 0n ? v << 1n : ((-v) << 1n) - 1n;
      let n = 1;
      while (z >= 0x80n) {
        z >>= 7n;
        n++;
      }
      return n;
    }
    let z = v >= 0 ? v * 2 : -v * 2 - 1;
    let n = 1;
    while (z >= 0x80) {
      z = Math.floor(z / 128);
      n++;
    }
    return n;
  }

  const subtract = (a, b) => (typeof a === 'number' && typeof b === 'number' && Number.isSafeInteger(a - b) ? a - b : BigInt(a) - BigInt(b));

  function scaleOf(v) {
    if (Object.is(v, -0)) return -1;
    for (let s = 0; s <= MAX_WRITE_SCALE; s++) {
      const m = Math.round(v * POW10[s]);
      if (!Number.isSafeInteger(m)) return -1;
      if (Object.is(m / POW10[s], v)) return s;
    }
    return -1;
  }

  function writePlainValues(w, type, values) {
    for (const v of values) {
      switch (type) {
        case 'bool': w.byte(v ? 1 : 0); break;
        case 'int':
        case 'datetime': w.varInt(v); break;
        case 'float': w.float64(v); break;
        case 'binary': w.blob(v); break;
        case 'decimal': writeDecimal(w, v); break;
        default: w.string(v); // string, and json (already stringified)
      }
    }
  }

  /** Chooses one column's encoding for its non-null values and writes them (spec 5.4). */
  function writeColumnBody(w, type, values) {
    switch (type) {
      case 'bool': {
        const bits = new Uint8Array((values.length + 7) >> 3);
        values.forEach((v, i) => {
          if (v) bits[i >> 3] |= 1 << (i & 7);
        });
        w.bytes(bits);
        return ENCODING.bitmap;
      }
      case 'int':
      case 'datetime': {
        if (values.length > 1) {
          let plain = 0;
          let delta = varIntSize(values[0]);
          const deltas = [];
          let fits = true;
          for (let i = 0; i < values.length; i++) {
            plain += varIntSize(values[i]);
            if (i === 0) continue;
            const d = subtract(values[i], values[i - 1]);
            if (typeof d === 'bigint' && (d < INT64_MIN || d > INT64_MAX)) {
              fits = false;
              break;
            }
            deltas.push(typeof d === 'bigint' ? normalizeBigInt(d) : d);
            delta += varIntSize(d);
          }
          if (fits && delta < plain) {
            w.varInt(values[0]);
            for (const d of deltas) w.varInt(d);
            return ENCODING.delta;
          }
        }
        writePlainValues(w, type, values);
        return ENCODING.plain;
      }
      case 'float': {
        const scales = values.map(scaleOf);
        let scaledSize = 0;
        for (let i = 0; i < values.length; i++) scaledSize += scales[i] < 0 ? 9 : 1 + varIntSize(Math.round(values[i] * POW10[scales[i]]));
        if (scaledSize < values.length * 8) {
          for (let i = 0; i < values.length; i++) {
            if (scales[i] < 0) {
              w.byte(255);
              w.float64(values[i]);
            } else {
              w.byte(scales[i]);
              w.varInt(Math.round(values[i] * POW10[scales[i]]));
            }
          }
          return ENCODING.scaled;
        }
        writePlainValues(w, type, values);
        return ENCODING.plain;
      }
      case 'decimal':
      case 'string': {
        const ids = new Map();
        for (const v of values) if (!ids.has(v)) ids.set(v, ids.size);
        if (values.length > 0 && ids.size * 2 <= values.length) {
          w.varUint(ids.size);
          for (const v of ids.keys()) {
            if (type === 'decimal') writeDecimal(w, v);
            else w.string(v);
          }
          for (const v of values) w.varUint(ids.get(v));
          return ENCODING.dictionary;
        }
        writePlainValues(w, type, values);
        return ENCODING.plain;
      }
      default:
        writePlainValues(w, type, values);
        return ENCODING.plain;
    }
  }

  /**
   * One chunk's payload in the columnar layout: `columnValues[j]` holds column j's `rowCount` stored values. `types[j]`
   * is its type, or a list's or object's definition.
   */
  function encodeColumnar(types, columnValues, rowCount) {
    const out = new ByteWriter(64 * 1024);
    for (let j = 0; j < types.length; j++) writeStream(out, types[j], columnValues[j], rowCount);
    return out.result();
  }

  /**
   * One stream (length, flags, nulls, body) of `count` entries. A list or object (spec 5.4) holds the streams of its
   * parts: a list its lengths (one per list that is not null) and its items, an object one stream per field.
   */
  function writeStream(out, type, all, count) {
    let nulls = null;
    const values = [];
    for (let r = 0; r < count; r++) {
      if (all[r] === null) {
        nulls ??= new Uint8Array((count + 7) >> 3);
        nulls[r >> 3] |= 1 << (r & 7);
      } else {
        values.push(all[r]);
      }
    }
    const body = new ByteWriter(1024);
    let encoding;
    if (typeof type === 'object') {
      encoding = ENCODING.nested;
      if (type.type === 'list') {
        writeStream(body, 'int', values.map((v) => v.length), values.length);
        const items = values.flat(1);
        writeStream(body, streamType(type.item), items, items.length);
      } else {
        type.fields.forEach((f, i) => writeStream(body, streamType(f), values.map((v) => v[i]), values.length));
      }
    } else encoding = writeColumnBody(body, type, values);
    const stream = body.result();
    out.varUint(1 + (nulls ? nulls.length : 0) + stream.length);
    out.byte(encoding | (nulls ? HAS_NULLS : 0));
    if (nulls) out.bytes(nulls);
    out.bytes(stream);
  }

  // -- statistics (the library's stats.js) --

  /** Key-form bytes of a bound (spec 6.5): the value encoding, except strings, which are bare UTF-8. */
  function encodeBound(type, key) {
    if (type === 'string') return utf8.encode(key);
    const w = new ByteWriter(16);
    switch (type) {
      case 'bool': w.byte(key ? 1 : 0); break;
      case 'int':
      case 'datetime': w.varInt(key); break;
      case 'float': w.float64(key); break;
      case 'decimal': writeDecimal(w, key); break;
      default: throw new JazminValidationError(`No bounds for type '${type}'`);
    }
    return w.result();
  }

  /** One chunk's null count and min/max for one column (spec 6.4). */
  class ColumnStats {
    constructor(type) {
      this.type = type;
      this.nulls = 0;
      this.min = undefined;
      this.max = undefined;
    }

    add(value) {
      if (value === null) {
        this.nulls++;
        return;
      }
      const type = this.type;
      if (type === 'bool' || type === 'int' || type === 'float' || type === 'string' || type === 'datetime') {
        const key = value === 0 ? 0 : value; // fold -0 into 0
        if (key !== key) return; // NaN
        if (this.min === undefined) this.min = this.max = key;
        else if (key < this.min) this.min = key;
        else if (key > this.max) this.max = key;
        return;
      }
      if (type !== 'decimal') return; // binary and json are not ordered
      const key = decimalKeyOf(value);
      if (this.min === undefined || compareDecimalKeys(key, this.min) < 0) this.min = key;
      if (this.max === undefined || compareDecimalKeys(key, this.max) > 0) this.max = key;
    }

    bounds() {
      const none = new Uint8Array(0);
      if (this.min === undefined) return { min: none, max: none };
      if (this.type === 'float' && (!Number.isFinite(this.min) || !Number.isFinite(this.max))) return { min: none, max: none };
      if (this.type === 'string') {
        // A prefix is still a lower bound; a cut max would not be an upper bound.
        let min = this.min;
        if (min.length > MAX_STRING_STAT) {
          let end = MAX_STRING_STAT;
          const code = min.charCodeAt(end - 1);
          if (code >= 0xd800 && code <= 0xdbff) end--;
          min = min.substring(0, end);
        }
        return { min: utf8.encode(min), max: this.max.length > MAX_STRING_STAT ? none : utf8.encode(this.max) };
      }
      return { min: encodeBound(this.type, this.min), max: encodeBound(this.type, this.max) };
    }
  }

  // -- catalog (the library's catalog.js) --

  function differences(values) {
    let previous = 0;
    return values.map((v) => {
      const d = v - previous;
      previous = v;
      return d;
    });
  }

  const writeRef = (ref) => (w) => w.uint(1, ref.offset).uint(2, ref.length);

  function writeColumnDefinition(c) {
    return (w) => {
      w.uint(1, c.position).string(2, c.name).uint(3, TYPE_IDS.get(c.type)).uint(4, c.required ? 1 : 0)
        .string(5, c.description).string(6, c.attributes);
      for (const f of c.fields ?? []) w.message(8, writeColumnDefinition(f), true); // objects: their fields (spec 5.4)
      if (c.item) w.message(9, writeColumnDefinition(c.item), true); // lists: their items
    };
  }

  /** A column's catalog definition, with a list's item or an object's fields. */
  function catalogColumn(c, position) {
    return {
      position, name: c.name, type: c.type, required: !c.nullable, description: c.description, attributes: c.attributes,
      ...(c.item ? { item: catalogColumn(c.item, 0) } : {}),
      ...(c.fields ? { fields: c.fields.map(catalogColumn) } : {}),
    };
  }

  function encodeStatisticsBlock(columns) {
    const w = new ProtoWriter();
    for (const c of columns) {
      w.message(1, (cw) => {
        cw.packed(1, c.nullCounts);
        for (const b of c.min) cw.always(2, b);
        for (const b of c.max) cw.always(3, b);
        for (const leaf of c.leaves ?? []) {
          cw.message(4, (lw) => {
            lw.packed(1, leaf.path);
            lw.packed(2, leaf.counts);
            lw.packed(3, leaf.nullCounts);
            for (const b of leaf.min) lw.always(4, b);
            for (const b of leaf.max) lw.always(5, b);
          }, true);
        }
      }, true);
    }
    return w.result();
  }

  /**
   * A nested column's leaves' statistics over one chunk's values (spec 6.4), depth first as the library keeps them:
   * { path (field positions; a list's item adds none), count (entries, null or not), stats }.
   */
  function leafStatsOf(column, values) {
    const leaves = [];
    const walk = (part, path, entries) => {
      if (part.type === 'list') {
        const items = [];
        for (const list of entries) if (list !== null) for (const item of list) items.push(item);
        walk(part.item, path, items);
      } else if (part.type === 'object') {
        part.fields.forEach((field, i) => {
          const parts = [];
          for (const object of entries) if (object !== null) parts.push(object[i]);
          walk(field, [...path, i], parts);
        });
      } else {
        const stats = new ColumnStats(part.type);
        for (const v of entries) stats.add(v);
        leaves.push({ path, count: entries.length, stats });
      }
    };
    walk(column, [], values);
    return leaves;
  }

  function encodeDirectory(chunks, statistics) {
    const w = new ProtoWriter();
    w.packed(1, differences(chunks.map((c) => c.ordinal)));
    w.packed(2, differences(chunks.map((c) => c.rowStart)));
    w.packed(3, chunks.map((c) => c.rowCount));
    w.packed(4, differences(chunks.map((c) => c.offset)));
    w.packed(5, chunks.map((c) => c.length));
    for (const s of statistics) w.message(7, (sw) => sw.packed(1, s.columns).message(2, writeRef(s.section)), true);
    return w.result();
  }

  function encodeFileHeader({ created, metadata, table, keyring, files }) {
    const w = new ProtoWriter();
    if (table.columns.some((c) => isNested(c.type))) w.string(1, NESTED_COLUMNS); // reader features (spec 12)
    w.int64(3, created).string(6, metadata);
    w.message(7, (tw) => {
      tw.string(1, table.name).uint(2, table.columns.length);
      tw.message(3, (gw) => {
        gw.string(1, '*');
        for (const c of table.columns) gw.message(2, writeColumnDefinition(c), true);
      }, true);
      tw.uint(6, table.rowCount).uint(8, table.chunkCount);
      for (const p of table.partitions) {
        tw.message(9, (pw) => {
          for (const s of p.segments) pw.message(2, writeRef(s), true);
        }, true);
      }
    }, true);
    if (keyring) w.message(8, (k) => k.bytes(1, keyring.data).bytes(2, keyring.index).bytes(3, keyring.files));
    if (files) {
      w.message(9, (fw) => {
        for (const d of files.directories) fw.message(1, (dw) => dw.string(1, d.group).message(2, writeRef(d.section)), true);
        fw.uint(2, files.nextContent);
      }, true);
    }
    return w.result();
  }

  // -- sections --

  async function deflateRaw(bytes) {
    const stream = new Blob([bytes]).stream().pipeThrough(new CompressionStream('deflate-raw'));
    return new Uint8Array(await new Response(stream).arrayBuffer());
  }

  /** AES-256-GCM with a fresh random nonce: nonce || ciphertext || tag, as the library writes. */
  async function encrypt(keyBytes, plaintext, aad) {
    const nonce = randomBytes(12);
    const key = await subtle.importKey('raw', keyBytes, 'AES-GCM', false, ['encrypt']);
    const sealed = new Uint8Array(await subtle.encrypt({ name: 'AES-GCM', iv: nonce, additionalData: aad, tagLength: 128 }, key, plaintext));
    return concat(nonce, sealed);
  }

  /** Normalized column definitions (the library's normalizeColumns), refusing indexes. */
  function writerColumns(columns) {
    if (!Array.isArray(columns) || columns.length === 0) throw new JazminValidationError('At least one column is required');
    const seen = new Set();
    return columns.map((c) => {
      if (!c || typeof c.name !== 'string' || c.name.length === 0) throw new JazminValidationError('Every column needs a non-empty name');
      if (seen.has(c.name)) throw new JazminValidationError(`Duplicate column '${c.name}'`);
      seen.add(c.name);
      if (!WRITE_TYPES.includes(c.type)) throw new JazminValidationError(`Column '${c.name}' has unknown type '${c.type}'`);
      if (c.index !== undefined && [].concat(c.index).length) {
        throw new JazminValidationError(`Column '${c.name}': indexes are not written in browsers (the owner's service adds them when it compacts)`);
      }
      return writerColumn(c, c.name, 0);
    });
  }

  /** A column (or a list's item, or an object's field) checked, with its parts (spec 5.4: at most 64 levels deep). */
  function writerColumn(c, path, depth) {
    if (depth > MAX_NESTING_DEPTH) throw validation(path, `nested more than ${MAX_NESTING_DEPTH} levels deep`);
    if (!WRITE_TYPES.includes(c.type)) throw new JazminValidationError(`Column '${path}' has unknown type '${c.type}'`);
    const column = {
      name: c.name, type: c.type, nullable: c.nullable !== false,
      description: c.description === undefined ? undefined : String(c.description),
      attributes: c.attributes === undefined ? undefined : JSON.stringify(c.attributes),
    };
    const part = (d, name, at) => {
      if (d === null || typeof d !== 'object') throw validation(at, 'needs a definition (an object with a type)');
      if (d.index !== undefined && [].concat(d.index).length) throw validation(at, 'items and fields cannot be indexed');
      return writerColumn({ ...d, name: d.name ?? name }, at, depth + 1);
    };
    if (c.type === 'list') {
      if (c.item === undefined || c.item === null) throw validation(path, 'a list needs an item');
      if (c.fields !== undefined) throw validation(path, 'a list has an item, not fields');
      column.item = part(c.item, 'item', `${path}[]`);
    } else if (c.type === 'object') {
      if (!Array.isArray(c.fields) || c.fields.length === 0) throw validation(path, 'an object needs at least one field');
      if (c.item !== undefined) throw validation(path, 'an object has fields, not an item');
      const names = new Set();
      column.fields = c.fields.map((f) => {
        if (!f || typeof f.name !== 'string' || f.name === '') throw validation(path, 'every field needs a non-empty name');
        if (names.has(f.name)) throw validation(path, `duplicate field '${f.name}'`);
        names.add(f.name);
        return part(f, f.name, `${path}.${f.name}`);
      });
    } else if (c.item !== undefined || c.fields !== undefined) {
      throw validation(path, 'only lists have an item and only objects have fields');
    }
    return column;
  }

  /**
   * Starts writing a file in the browser: one table, locked with a key ("jzk1-...", for example a submission key), a
   * password, or nothing. options: { columns, key | password, kdfIterations, metadata, codec: 'deflate' | 'none',
   * chunkRows, chunkBytes, now, files }. Rows go in with writeRows / writeRow and files with addFile (await each call);
   * finish() returns the file as a Blob. Shared (access-controlled) files, indexes, several tables, viewer package
   * settings and sortedBy are not written in browsers.
   */
  async function createWriter(options = {}) {
    if (options === null || typeof options !== 'object') throw new JazminValidationError('options must be an object');
    for (const name of Object.keys(options)) {
      if (NOT_IN_BROWSERS[name]) throw new JazminValidationError(NOT_IN_BROWSERS[name]);
      if (!WRITE_OPTIONS.has(name)) throw new JazminValidationError(`Unknown option '${name}'`);
    }
    const {
      metadata = {}, codec = WRITE_DEFAULTS.codec, chunkRows = WRITE_DEFAULTS.chunkRows, chunkBytes = WRITE_DEFAULTS.chunkBytes,
      key, password, kdfIterations = WRITE_DEFAULTS.kdfIterations, now,
    } = options;
    const columns = writerColumns(options.columns);
    if (metadata === null || typeof metadata !== 'object' || Array.isArray(metadata)) throw new JazminValidationError('metadata must be a plain object');
    if (codec !== 'deflate' && codec !== 'none') {
      throw new JazminValidationError(codec === 'brotli' ? "Browsers can't compress with Brotli: use 'deflate'" : `Unknown codec '${codec}'`);
    }
    if (codec === 'deflate') {
      try {
        new CompressionStream('deflate-raw'); // eslint-disable-line no-new
      } catch {
        throw new JazminError("This browser can't compress (CompressionStream 'deflate-raw' needs Chrome 103, Firefox 113 or Safari 16.4): pass codec: 'none'");
      }
    }
    for (const [name, value] of [['chunkRows', chunkRows], ['chunkBytes', chunkBytes]]) {
      if (!Number.isInteger(value) || value < 1) throw new JazminValidationError(`${name} must be a positive integer`);
    }
    if (key && password) throw new JazminValidationError('Supply either key or password, not both');
    if (password !== undefined && (typeof password !== 'string' || password.length === 0)) throw new JazminValidationError('password must be a non-empty string');
    if (password && (!Number.isInteger(kdfIterations) || kdfIterations < MIN_KDF_ITERATIONS || kdfIterations > MAX_KDF_ITERATIONS)) {
      throw new JazminValidationError(`kdfIterations must be from ${MIN_KDF_ITERATIONS} to ${MAX_KDF_ITERATIONS}`);
    }
    const encrypted = Boolean(key || password);
    if (encrypted && !subtle) throw new JazminError("Encrypting needs the browser's built-in cryptography (crypto.subtle), which pages on plain http:// don't have");
    let keyBytes = null;
    if (key) {
      const parsed = await parseKey(typeof key === 'string' ? key : String(key));
      if (parsed.kind !== 'owner') throw new JazminKeyError("An access key can't write a file: lock what you send back with your submission key (reader.submissionKey, after opening the shared file)");
      keyBytes = parsed.bytes;
    }
    const created = now === undefined || now === null ? Date.now() : now instanceof Date ? now.getTime() : typeof now === 'string' ? Date.parse(now) : now;
    if (!Number.isFinite(created)) throw new JazminValidationError(`Invalid time '${now}'`);

    // Random bytes are drawn in the library's order: file id, salt, keyring, then one nonce per section.
    const fileId = randomBytes(16);
    const salt = encrypted ? randomBytes(32) : new Uint8Array(32);
    const master = password ? await pbkdf2(password, salt, kdfIterations) : keyBytes;
    const keyring = encrypted ? { data: randomBytes(32), index: randomBytes(32) } : null;
    const sectionKey = (sectionId, group = 'data') => (master ? hkdf(master, keyring[group], `JAZMIN/1/${sectionId}`) : null);

    const parts = [];
    let position = 0;
    const emit = (bytes) => {
      parts.push(bytes);
      position += bytes.length;
    };
    /** A section: 16-byte envelope, then the payload, compressed (when that helps) and encrypted (spec 5.3, 7). */
    const section = async (raw, sectionId, sectionKeyBytes, sectionCodec = codec) => {
      let codecId = sectionCodec === 'deflate' ? CODEC_DEFLATE : CODEC_NONE;
      let body = raw;
      if (codecId === CODEC_DEFLATE) {
        body = await deflateRaw(raw);
        if (body.length >= raw.length) {
          codecId = CODEC_NONE; // compression did not help: stored as is
          body = raw;
        }
      }
      const envelope = new Uint8Array(ENVELOPE);
      const v = view(envelope);
      envelope[0] = codecId;
      envelope[1] = sectionKeyBytes ? 1 : 0;
      v.setUint32(4, raw.length, true);
      if (sectionKeyBytes) body = await encrypt(sectionKeyBytes, body, concat(fileId, envelope.subarray(0, 8), utf8.encode(sectionId)));
      v.setUint32(8, body.length, true);
      v.setUint32(12, crc32(body), true);
      return concat(envelope, body);
    };
    /** A catalog section; tiny ones are stored uncompressed, as the library does. */
    const writeSection = async (raw, sectionId, group) => {
      const s = await section(raw, sectionId, await sectionKey(sectionId, group), raw.length < TINY_SECTION ? 'none' : codec);
      const ref = { offset: position, length: s.length };
      emit(s);
      return ref;
    };

    const preamble = new Uint8Array(PREAMBLE);
    preamble.set(MAGIC, 0);
    view(preamble).setUint16(4, (encrypted ? FLAG_ENCRYPTED : 0) | (password ? FLAG_PASSWORD : 0), true);
    preamble.set(fileId, 8);
    preamble.set(salt, 24);
    view(preamble).setUint32(56, password ? kdfIterations : 0, true);
    emit(preamble);

    const types = columns.map((c) => c.type);
    const streamTypes = columns.map(streamType);
    const names = new Set(columns.map((c) => c.name));
    const chunks = []; // { ordinal, rowStart, rowCount, offset, length, stats }
    let values = types.map(() => []);
    let stats = types.map((t) => new ColumnStats(t));
    let inChunk = 0;
    let chunkSize = 0;
    let rowCount = 0;
    let busy = false;
    let finished = false;

    // Embedded files (spec 6.8): path -> entry, and each distinct content stored once (by SHA-256).
    const fileEntries = new Map();
    const fileContents = new Map();
    const storeFile = async (entry) => {
      const src = await fileInput(entry);
      if (fileEntries.has(src.path)) throw new JazminValidationError(`File '${src.path}' is added twice`);
      let stored = fileContents.get(src.sha256);
      if (!stored) {
        const id = fileContents.size;
        const contentKey = encrypted ? randomBytes(32) : null; // one random key per stored content
        const blocks = [];
        for (let offset = 0, b = 0; offset < src.bytes.length; offset += FILE_BLOCK_SIZE, b++) {
          const sectionId = `file/${id}/${b}`;
          const s = await section(src.bytes.subarray(offset, offset + FILE_BLOCK_SIZE), sectionId, contentKey ? await hkdf(contentKey, salt, `JAZMIN/1/${sectionId}`) : null);
          blocks.push({ offset: position, length: s.length });
          emit(s);
        }
        stored = { id, size: src.bytes.length, sha256: src.sha256, blockSize: FILE_BLOCK_SIZE, ...(contentKey ? { key: bytesToBase64(contentKey) } : {}), blocks };
        fileContents.set(src.sha256, stored);
      }
      fileEntries.set(src.path, { path: src.path, type: src.type, groups: src.groups, content: stored.id });
    };
    if (options.files !== undefined && !Array.isArray(options.files)) throw new JazminValidationError('files must be an array');
    for (const f of options.files ?? []) await storeFile(f);

    const flushChunk = async () => {
      if (inChunk === 0) return;
      const ordinal = chunks.length;
      const sectionId = `0/chunk/${ordinal}/*`;
      const s = await section(encodeColumnar(streamTypes, values, inChunk), sectionId, await sectionKey(sectionId));
      columns.forEach((c, i) => {
        if (isNested(c.type)) stats[i].leaves = leafStatsOf(c, values[i]); // spec 6.4, as the library writes them
      });
      chunks.push({ ordinal, rowStart: rowCount - inChunk, rowCount: inChunk, offset: position, length: s.length, stats });
      emit(s);
      values = types.map(() => []);
      stats = types.map((t) => new ColumnStats(t));
      inChunk = 0;
      chunkSize = 0;
    };

    const addRow = async (row) => {
      if (row === null || typeof row !== 'object') throw new JazminValidationError('Each row must be an object');
      for (const name in row) if (!names.has(name)) throw new JazminValidationError(`Row ${rowCount}: unknown column '${name}'`);
      const normalized = columns.map((c) => {
        const v = isNested(c.type) ? normalizeNested(c, row[c.name], c.name) : normalizeWriteValue(c.type, row[c.name], c.name);
        if (v === null && !c.nullable) throw new JazminValidationError(`Row ${rowCount}: column '${c.name}' is not nullable`);
        return v;
      });
      for (let i = 0; i < types.length; i++) {
        let v = normalized[i];
        if (v !== null && types[i] === 'json') v = JSON.stringify(v);
        values[i].push(v);
        chunkSize += estimateSize(types[i], v);
        stats[i].add(normalized[i]);
      }
      rowCount++;
      inChunk++;
      if (inChunk >= chunkRows || chunkSize >= chunkBytes) await flushChunk();
    };

    /** Runs one call at a time: each must be awaited before the next. */
    const step = async (work) => {
      if (finished) throw new JazminValidationError('Writer is already finished');
      if (busy) throw new JazminValidationError('Await the previous call before the next one');
      busy = true;
      try {
        return await work();
      } finally {
        busy = false;
      }
    };

    return {
      columns: columns.map((c) => ({ name: c.name, type: c.type, nullable: c.nullable })),
      get rowCount() {
        return rowCount;
      },
      /** Adds one row. */
      writeRow: (row) => step(() => addRow(row)),
      /** Adds rows (any iterable, or an async one). */
      writeRows: (rows) => step(async () => {
        for await (const row of rows) await addRow(row);
      }),
      /**
       * Stores a file: addFile({ path, content, type, groups }) or addFile(path, content, { type, groups }). content is a
       * File, Blob, Uint8Array, ArrayBuffer or string; the type defaults from the path's extension. Identical content is
       * stored once; adding a path twice is an error.
       */
      addFile: (entryOrPath, content, fileOptions = {}) => step(() => storeFile(typeof entryOrPath === 'string' ? { ...fileOptions, path: entryOrPath, content } : entryOrPath)),
      /** Writes the statistics, directory, header and trailer; returns the file as a Blob. */
      finish: () => step(async () => {
        await flushChunk();
        const partitions = [];
        if (chunks.length) {
          // One statistics block per column (spec 6.4), then the chunk directory.
          const statistics = [];
          for (let col = 0; col < types.length; col++) {
            const bounds = chunks.map((c) => c.stats[col].bounds());
            const first = chunks[0].stats[col].leaves;
            const leaves = first ? first.map((leaf, k) => {
              const leafBounds = chunks.map((c) => c.stats[col].leaves[k].stats.bounds());
              return {
                path: leaf.path, counts: chunks.map((c) => c.stats[col].leaves[k].count), nullCounts: chunks.map((c) => c.stats[col].leaves[k].stats.nulls),
                min: leafBounds.map((b) => b.min), max: leafBounds.map((b) => b.max),
              };
            }) : [];
            const raw = encodeStatisticsBlock([{ nullCounts: chunks.map((c) => c.stats[col].nulls), min: bounds.map((b) => b.min), max: bounds.map((b) => b.max), leaves }]);
            statistics.push({ columns: [col], section: await writeSection(raw, `0/stats/*/${col}`) });
          }
          partitions.push({ segments: [await writeSection(encodeDirectory(chunks, statistics), '0/dir/*')] });
        }
        const table = {
          name: '', rowCount, chunkCount: chunks.length, partitions,
          columns: columns.map(catalogColumn),
        };
        let files = null;
        if (fileEntries.size) {
          // One directory: every file, with its groups, and the contents they use (the library's #writeFileDirectories).
          if (keyring) keyring.files = randomBytes(32);
          const entries = [...fileEntries.values()].sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
          const byId = new Map([...fileContents.values()].map((c) => [c.id, c]));
          const directory = {
            files: entries.map((e) => ({ path: e.path, type: e.type, content: e.content, groups: e.groups })),
            contents: [...new Set(entries.map((e) => e.content))].sort((a, b) => a - b).map((id) => byId.get(id)),
          };
          files = { directories: [{ group: '*', section: await writeSection(utf8.encode(JSON.stringify(directory)), 'files/dir', 'files') }], nextContent: fileContents.size };
        }
        const headerKey = master ? await hkdf(master, salt, 'JAZMIN/1/header') : null;
        const header = await section(encodeFileHeader({ created, metadata: JSON.stringify(metadata), table, keyring, files }), 'header', headerKey);
        const headerOffset = position;
        emit(header);
        const trailer = new Uint8Array(TRAILER);
        const t = view(trailer);
        t.setBigUint64(0, BigInt(headerOffset), true);
        t.setUint32(8, header.length, true);
        t.setUint32(36, crc32(trailer.subarray(0, 36)), true);
        trailer.set(MAGIC, 40);
        emit(trailer);
        finished = true;
        return new Blob(parts, { type: 'application/octet-stream' });
      }),
    };
  }

  /** Writes rows into a new file in one call: createWriter(options), writeRows(rows), finish(). Returns a Blob. */
  async function write(rows, options) {
    const writer = await createWriter(options);
    await writer.writeRows(rows);
    return writer.finish();
  }

  // ---- changes made through a document (docs/design/editable-documents.md, spec 7.9): the library's writeChanges ----

  const CHANGE_OPS = ['add', 'update', 'delete'];
  const changeKeyText = (row, key) => JSON.stringify(key.map((k) => {
    const v = row[k];
    return v instanceof Date ? v.toISOString() : typeof v === 'bigint' ? `${v}n` : v;
  }));
  const showKey = (row, key) => key.map((k) => `${k} ${row[k] instanceof Date ? row[k].toISOString() : String(row[k])}`).join(', ');
  const changeDefinition = ({ name, type, nullable, item, fields }) => ({
    name, type, nullable: nullable !== false, ...(item ? { item: changeDefinition(item) } : {}), ...(fields ? { fields: fields.map(changeDefinition) } : {}),
  });

  /**
   * A call's changes as [{ op, key, values }], checked against what the document allows (`editable`: its columns the key
   * sees) and what the key may send (`allowed`: narrowed by its limit, spec 7.9.1), as the library checks.
   */
  function changeList(changes, edit, editable, allowed) {
    if (changes === null || typeof changes !== 'object' || Array.isArray(changes)) throw new JazminValidationError('Changes are { update, add, delete }: lists of rows');
    for (const name of Object.keys(changes)) if (!CHANGE_OPS.includes(name)) throw new JazminValidationError(`Changes: unknown '${name}' (update, add, delete)`);
    const out = [];
    const seen = new Set();
    for (const op of CHANGE_OPS) {
      const list = changes[op];
      if (list === undefined || list === null) continue;
      if (!Array.isArray(list)) throw new JazminValidationError(`Changes: ${op} must be a list of rows`);
      if (list.length && op === 'add' && !edit.add) throw new JazminValidationError("This document doesn't allow adding rows");
      if (list.length && op === 'delete' && !edit.delete) throw new JazminValidationError("This document doesn't allow deleting rows");
      if (list.length && op === 'add' && !allowed.add) throw new JazminValidationError("This key can't add rows");
      if (list.length && op === 'delete' && !allowed.delete) throw new JazminValidationError("This key can't delete rows");
      for (const row of list) {
        if (row === null || typeof row !== 'object' || Array.isArray(row)) throw new JazminValidationError(`Changes: ${op} must be a list of rows (objects)`);
        const key = {};
        for (const k of edit.key) {
          if (row[k] === undefined || row[k] === null) throw new JazminValidationError(`Changes: a row to ${op} without its key column '${k}'`);
          key[k] = row[k];
        }
        const values = {};
        for (const [name, value] of Object.entries(row)) {
          if (edit.key.includes(name)) continue;
          if (op === 'delete') throw new JazminValidationError(`Changes: give the rows to delete by their key only ('${name}' isn't a key column)`);
          if (!editable.has(name)) throw new JazminValidationError(`Column '${name}' can't be changed through this document`);
          if (!allowed.columns.includes(name)) throw new JazminValidationError(`Column '${name}' can't be changed with this key`);
          values[name] = value === undefined ? null : value;
        }
        if (op === 'update' && !Object.keys(values).length) throw new JazminValidationError(`Changes: the update of ${showKey(key, edit.key)} changes nothing`);
        const text = changeKeyText(key, edit.key);
        if (seen.has(text)) throw new JazminValidationError(`Changes: ${showKey(key, edit.key)} appears twice: one change per row`);
        seen.add(text);
        out.push({ op, key, values });
      }
    }
    if (!out.length) throw new JazminValidationError('No changes to save');
    return out;
  }

  /**
   * A change file (a Blob) for changes to `source`, a file opened here whose document allows them (package.edit): as
   * the library's writeChanges, with the earlier values from `source`. Sealed with a shared file's submission key; give
   * a file that isn't shared its key or password ({ key } / { password }).
   */
  async function writeChanges(source, changes, { key, password } = {}) {
    const edit = source.package?.edit;
    if (!edit) throw new JazminValidationError("This file's document doesn't allow changes (it has no package.edit)");
    let seal;
    if (source.access) {
      if (source.access.isOwner) throw new JazminValidationError("A shared file's owner changes it directly, not with a change file");
      if (!source.submissionKey) throw new JazminValidationError('This shared file has no submission keys yet (written before they existed): its owner adds them with any rewrite');
      seal = { key: source.submissionKey };
    } else if (source.encrypted) {
      if (!key && !password) throw new JazminValidationError('Give the key or password the file opens with, to seal its changes with');
      seal = key ? { key } : { password };
    } else {
      seal = {};
    }
    // A shared file's grant may limit what its key sends back (spec 7.9.1); a limit an older release lost allows nothing.
    const limit = source.access && !source.access.isOwner ? source.access : null;
    if (limit?.editLost) throw new JazminValidationError("This key's limits were lost: ask the file's owner to grant it again");
    const tableName = edit.table ?? source.tables[0];
    const reader = source.table === tableName ? source : await source.openTable(tableName);
    const columns = new Map(reader.columns.map((c) => [c.name, c]));
    for (const k of edit.key) if (!columns.has(k)) throw new JazminValidationError(`The key column '${k}' isn't visible with this key`);
    const visible = new Set(edit.columns.filter((n) => columns.has(n))); // the document's columns this key sees
    const allowed = {
      columns: edit.columns.filter((n) => visible.has(n) && (!limit?.edit?.columns || limit.edit.columns.includes(n))),
      add: edit.add === true && limit?.edit?.add !== false,
      delete: edit.delete === true && limit?.edit?.delete !== false,
    };
    if (limit?.edit && !allowed.columns.length && !allowed.add && !allowed.delete) throw new JazminValidationError("This key can't send changes to this document");
    const editable = allowed.columns; // the change file lists what this key may change
    const list = changeList(changes, edit, visible, allowed);
    const current = new Map();
    for (let i = 0; i < list.length; i += 500) {
      const batch = list.slice(i, i + 500).map((c) => c.key);
      const filter = edit.key.length === 1
        ? { [edit.key[0]]: { in: batch.map((r) => r[edit.key[0]]) } }
        : { or: batch.map((r) => Object.fromEntries(edit.key.map((k) => [k, r[k]]))) };
      for await (const row of reader.find(filter)) current.set(changeKeyText(row, edit.key), row);
    }
    const rows = list.map(({ op, key: k, values }) => {
      const now = current.get(changeKeyText(k, edit.key));
      if (op === 'add' && now) throw new JazminValidationError(`A row with ${showKey(k, edit.key)} is already there: change it instead`);
      if (op !== 'add' && !now) throw new JazminValidationError(`No row with ${showKey(k, edit.key)} is visible with this key`);
      const set = Object.keys(values);
      const row = { 'jazmin.op': op, 'jazmin.set': op === 'delete' ? null : set, ...k };
      for (const n of editable) {
        row[n] = n in values ? values[n] : null;
        row[`jazmin.before.${n}`] = op === 'delete' || (op === 'update' && n in values) ? now[n] : null;
      }
      return row;
    });
    const defs = [
      { name: 'jazmin.op', type: 'string', nullable: false },
      { name: 'jazmin.set', type: 'json' },
      ...edit.key.map((k) => changeDefinition(columns.get(k))),
      ...editable.map((n) => ({ ...changeDefinition(columns.get(n)), nullable: true })),
      ...editable.map((n) => ({ ...changeDefinition(columns.get(n)), name: `jazmin.before.${n}`, nullable: true })),
    ];
    const metadata = {
      'jazmin.changes': {
        version: 1, file: source.fileId, table: reader.table, key: edit.key, columns: editable, sender: source.access?.keyId ?? null,
        based: { writtenAt: source.writtenAt.toISOString(), appendCount: source.appendCount },
      },
    };
    return write(rows, { columns: defs, metadata, ...seal });
  }

  const API_WRITER = { createWriter, write, writeChanges };

  // ---- queries with arrow functions (docs/design/js-queries.md): js/src/lambda.js, as it is, and js/src/query.js ----
  // The translator reads where functions into filters; see lambda.js for how it stays exact or lets more rows through.

  // ---- reading a function's text ----------------------------------------------------------------------------------

  const PUNCTUATORS = ['===', '!==', '...', '=>', '==', '!=', '<=', '>=', '&&', '||', '??', '?.', '(', ')', '[', ']', '{', '}', ',', '.', '<', '>', '!', '+', '-', '*', '/', '%', '?', ':', ';', '='];
  const IDENT_START = /[\p{L}_$]/u;
  const IDENT_PART = /[\p{L}\p{N}_$‌‍]/u;

  /** The tokens of a function's text: { type: 'ident' | 'number' | 'string' | 'template' | 'punct', value }. */
  function tokenize(text) {
    const tokens = [];
    let i = 0;
    while (i < text.length) {
      const ch = text[i];
      if (/\s/.test(ch)) {
        i++;
      } else if (text.startsWith('//', i)) {
        const end = text.indexOf('\n', i);
        i = end < 0 ? text.length : end;
      } else if (text.startsWith('/*', i)) {
        const end = text.indexOf('*/', i + 2);
        if (end < 0) throw new SyntaxError('comment');
        i = end + 2;
      } else if (IDENT_START.test(ch)) {
        let j = i + 1;
        while (j < text.length && IDENT_PART.test(text[j])) j++;
        tokens.push({ type: 'ident', value: text.slice(i, j) });
        i = j;
      } else if (/[0-9]/.test(ch) || (ch === '.' && /[0-9]/.test(text[i + 1] ?? ''))) {
        const m = /^(?:0[xX][0-9a-fA-F_]+|0[oO][0-7_]+|0[bB][01_]+|(?:[0-9][0-9_]*)?\.?[0-9_]*(?:[eE][+-]?[0-9_]+)?)n?/.exec(text.slice(i));
        const raw = m[0].replace(/_/g, '');
        tokens.push({ type: 'number', value: raw.endsWith('n') ? BigInt(raw.slice(0, -1)) : Number(raw) });
        i += m[0].length;
      } else if (ch === '"' || ch === "'") {
        let j = i + 1;
        let value = '';
        while (j < text.length && text[j] !== ch) {
          if (text[j] === '\\') {
            const [decoded, used] = escape(text, j + 1);
            value += decoded;
            j += 1 + used;
          } else {
            value += text[j++];
          }
        }
        if (j >= text.length) throw new SyntaxError('string');
        tokens.push({ type: 'string', value });
        i = j + 1;
      } else if (ch === '`') {
        let j = i + 1;
        let value = '';
        let plain = true;
        while (j < text.length && text[j] !== '`') {
          if (text[j] === '\\') {
            const [decoded, used] = escape(text, j + 1);
            value += decoded;
            j += 1 + used;
          } else {
            if (text[j] === '$' && text[j + 1] === '{') plain = false;
            value += text[j++];
          }
        }
        if (j >= text.length) throw new SyntaxError('template');
        tokens.push(plain ? { type: 'string', value } : { type: 'template', value });
        i = j + 1;
      } else {
        const p = PUNCTUATORS.find((s) => text.startsWith(s, i));
        if (!p) throw new SyntaxError(`character ${ch}`);
        tokens.push({ type: 'punct', value: p });
        i += p.length;
      }
    }
    return tokens;
  }

  /** An escape in a string literal, after its backslash: [the character(s), the length read]. */
  function escape(text, i) {
    const ch = text[i];
    const simple = { n: '\n', t: '\t', r: '\r', b: '\b', f: '\f', v: '\v', 0: '\0' };
    if (ch in simple && !(ch === '0' && /[0-9]/.test(text[i + 1] ?? ''))) return [simple[ch], 1];
    if (ch === 'x') return [String.fromCharCode(parseInt(text.slice(i + 1, i + 3), 16)), 3];
    if (ch === 'u' && text[i + 1] === '{') {
      const end = text.indexOf('}', i);
      return [String.fromCodePoint(parseInt(text.slice(i + 2, end), 16)), end - i + 1];
    }
    if (ch === 'u') return [String.fromCharCode(parseInt(text.slice(i + 1, i + 5), 16)), 5];
    if (ch === '\r' && text[i + 1] === '\n') return ['', 2];
    if (ch === '\n' || ch === '\r') return ['', 1];
    return [ch, 1];
  }

  /** A small expression parser over the tokens: the parts of JavaScript filters are written in. */
  class Parser {
    constructor(tokens) {
      this.tokens = tokens;
      this.at = 0;
    }

    peek(offset = 0) {
      return this.tokens[this.at + offset];
    }

    is(value, offset = 0) {
      const t = this.peek(offset);
      return Boolean(t) && t.type === 'punct' && t.value === value;
    }

    isWord(value, offset = 0) {
      const t = this.peek(offset);
      return Boolean(t) && t.type === 'ident' && t.value === value;
    }

    take(value) {
      if (!this.is(value)) throw new SyntaxError(`expected ${value}`);
      this.at++;
    }

    done() {
      return this.at >= this.tokens.length;
    }

    // Binary operators by precedence: a higher number binds tighter.
    static BINARY = { '??': 1, '||': 1, '&&': 2, '===': 3, '!==': 3, '==': 3, '!=': 3, '<': 4, '<=': 4, '>': 4, '>=': 4, '+': 5, '-': 5, '*': 6, '/': 6, '%': 6 };

    expression(min = 0) {
      let left = this.unary();
      for (;;) {
        const t = this.peek();
        const precedence = t?.type === 'punct' ? Parser.BINARY[t.value] : undefined;
        if (precedence === undefined || precedence <= min) break;
        this.at++;
        const right = this.expression(precedence);
        left = { kind: t.value === '&&' || t.value === '||' || t.value === '??' ? 'logical' : 'binary', op: t.value, left, right };
      }
      if (min === 0 && this.is('?')) {
        this.at++;
        const yes = this.expression();
        this.take(':');
        return { kind: 'conditional', test: left, yes, no: this.expression() };
      }
      return left;
    }

    unary() {
      if (this.is('!') || this.is('-') || this.is('+')) {
        const op = this.peek().value;
        this.at++;
        return { kind: 'unary', op, argument: this.unary() };
      }
      return this.postfix(this.primary());
    }

    primary() {
      const t = this.peek();
      if (!t) throw new SyntaxError('end');
      this.at++;
      if (t.type === 'number' || t.type === 'string') return { kind: 'literal', value: t.value };
      if (t.type === 'template') return { kind: 'unknown' };
      if (t.type === 'ident') {
        if (t.value === 'true' || t.value === 'false') return { kind: 'literal', value: t.value === 'true' };
        if (t.value === 'null') return { kind: 'literal', value: null };
        if (t.value === 'undefined') return { kind: 'literal', value: undefined };
        if (t.value === 'new') {
          const callee = this.primary();
          const args = this.is('(') ? this.args() : [];
          return { kind: 'new', callee, args };
        }
        if (t.value === 'typeof' || t.value === 'void' || t.value === 'await' || t.value === 'function' || t.value === 'class') throw new SyntaxError(t.value);
        if (this.is('=>')) throw new SyntaxError('function');
        return { kind: 'ident', name: t.value };
      }
      if (t.value === '(') {
        if (this.isArrowAhead()) throw new SyntaxError('function');
        const inner = this.expression();
        this.take(')');
        return inner;
      }
      if (t.value === '[') {
        const elements = [];
        while (!this.is(']')) {
          if (this.is('...')) throw new SyntaxError('spread');
          elements.push(this.expression());
          if (!this.is(']')) this.take(',');
        }
        this.take(']');
        return { kind: 'array', elements };
      }
      throw new SyntaxError(t.value);
    }

    /** After '(': does a parameter list and '=>' follow (a function inside the expression)? */
    isArrowAhead() {
      let depth = 1;
      for (let k = this.at; k < this.tokens.length; k++) {
        const t = this.tokens[k];
        if (t.type !== 'punct') continue;
        if (t.value === '(') depth++;
        else if (t.value === ')' && --depth === 0) return this.tokens[k + 1]?.type === 'punct' && this.tokens[k + 1].value === '=>';
      }
      return false;
    }

    postfix(node) {
      for (;;) {
        if (this.is('.') || this.is('?.')) {
          const optional = this.peek().value === '?.';
          this.at++;
          if (optional && this.is('(')) {
            node = { kind: 'call', callee: node, args: this.args(), optional };
            continue;
          }
          if (optional && this.is('[')) {
            this.at++;
            node = { kind: 'member', object: node, property: this.expression(), computed: true, optional };
            this.take(']');
            continue;
          }
          const name = this.peek();
          if (name?.type !== 'ident') throw new SyntaxError('property');
          this.at++;
          node = { kind: 'member', object: node, property: name.value, computed: false, optional };
        } else if (this.is('[')) {
          this.at++;
          node = { kind: 'member', object: node, property: this.expression(), computed: true, optional: false };
          this.take(']');
        } else if (this.is('(')) {
          node = { kind: 'call', callee: node, args: this.args(), optional: false };
        } else {
          return node;
        }
      }
    }

    args() {
      this.take('(');
      const list = [];
      while (!this.is(')')) {
        if (this.is('...')) throw new SyntaxError('spread');
        list.push(this.expression());
        if (!this.is(')')) this.take(',');
      }
      this.take(')');
      return list;
    }
  }

  /**
   * A function's parameters and body, from its text: { params: [names], destructured: Set | null, body: expression
   * node | null (a body this reader can't follow), tokens }. Arrow functions with an expression or `{ return …; }` body,
   * and `function (…) { return …; }`.
   */
  function readFunction(fn) {
    let tokens;
    const text = Function.prototype.toString.call(fn);
    try {
      if (text.includes('[native code]')) throw new SyntaxError('native'); // built in, or bound: its text says nothing
      tokens = tokenize(text);
    } catch {
      return { params: null, destructured: null, body: null, tokens: null };
    }
    const p = new Parser(tokens);
    const params = [];
    let destructured = null;
    let header = false; // the parameters were read: a body that can't be read still has them
    try {
      if (p.isWord('async')) throw new SyntaxError('async');
      if (p.isWord('function')) {
        p.at++;
        if (p.is('*')) throw new SyntaxError('generator');
        if (p.peek()?.type === 'ident') p.at++; // its name
      }
      const param = () => {
        if (p.is('{')) {
          p.at++;
          destructured = new Set();
          while (!p.is('}')) {
            const name = p.peek();
            if (name?.type !== 'ident' || p.is(':', 1) || p.is('=', 1)) throw new SyntaxError('pattern');
            destructured.add(name.value);
            p.at++;
            if (!p.is('}')) p.take(',');
          }
          p.take('}');
          params.push(null);
          return;
        }
        const name = p.peek();
        if (name?.type !== 'ident' || p.is('=', 1)) throw new SyntaxError('parameter');
        params.push(name.value);
        p.at++;
      };
      if (p.is('(')) {
        p.at++;
        while (!p.is(')')) {
          param();
          if (!p.is(')')) p.take(',');
        }
        p.take(')');
      } else {
        param();
      }
      if (p.is('=>')) p.at++;
      else if (!p.is('{')) throw new SyntaxError('header');
      header = true;
      let body;
      if (p.is('{')) {
        p.at++;
        if (!p.isWord('return')) throw new SyntaxError('statements');
        p.at++;
        body = p.expression();
        if (p.is(';')) p.at++;
        p.take('}');
      } else {
        body = p.expression();
      }
      if (!p.done()) throw new SyntaxError('more');
      return { params, destructured, body, tokens };
    } catch {
      return header ? { params, destructured, body: null, tokens } : { params: null, destructured: null, body: null, tokens: null };
    }
  }

  /**
   * The row's columns a function reads: a Set of names, or '*' when it uses the row in a way that may read any column
   * (passes it on, spreads it, or reads a property whose name is computed). Read from the tokens, so it works for any
   * body, not only those that can be translated.
   */
  function columnsRead(fn, index = 0) {
    const { params, destructured, tokens } = readFunction(fn);
    if (destructured && params?.[index] === null) return new Set(destructured);
    if (params && params.length <= index) return new Set(); // the function doesn't take that argument
    const row = params?.[index];
    if (!tokens || !row) return tokens && params && params.length === 0 ? new Set() : '*';
    if (tokens.some((t) => t.type === 'template')) return '*'; // `${…}` holds code this doesn't look into
    const names = new Set();
    // The parameters themselves come first in the tokens: skip past the '=>' or the body's '{'.
    let start = tokens.findIndex((t) => t.type === 'punct' && (t.value === '=>' || t.value === '{'));
    if (start < 0) return '*';
    for (let k = start + 1; k < tokens.length; k++) {
      const t = tokens[k];
      if (t.type !== 'ident' || t.value !== row) continue;
      const before = tokens[k - 1];
      if (before?.type === 'punct' && (before.value === '.' || before.value === '?.')) continue; // a property named like the row
      const next = tokens[k + 1];
      const name = tokens[k + 2];
      if (next?.type === 'punct' && (next.value === '.' || next.value === '?.') && name?.type === 'ident') names.add(name.value);
      else if (next?.type === 'punct' && next.value === '[' && name?.type === 'string' && tokens[k + 3]?.value === ']') names.add(name.value);
      else return '*';
    }
    return names;
  }

  // ---- functions to filters -----------------------------------------------------------------------------------------

  const RELATIONAL = { '<': 'lt', '<=': 'lte', '>': 'gt', '>=': 'gte' };
  const FLIP = { '<': '>', '<=': '>=', '>': '<', '>=': '<=', '===': '===', '!==': '!==', '==': '==', '!=': '!=' };

  /** What JavaScript gives for `a op b`, for the null rows a filter leaves out. */
  function js(op, a, b) {
    switch (op) {
      case '<': return a < b;
      case '<=': return a <= b;
      case '>': return a > b;
      case '>=': return a >= b;
      case '===': return a === b;
      case '!==': return a !== b;
      case '==': return a == b; // eslint-disable-line eqeqeq
      case '!=': return a != b; // eslint-disable-line eqeqeq
      default: return false;
    }
  }

  const bits = new Float64Array(1);
  const raw = new BigUint64Array(bits.buffer);
  /** The next number above x (one unit in the last place). */
  function nextUp(x) {
    if (Number.isNaN(x) || x === Infinity) return x;
    if (x === 0) return Number.MIN_VALUE;
    bits[0] = x;
    raw[0] += x > 0 ? 1n : -1n;
    return bits[0];
  }
  const nextDown = (x) => -nextUp(-x);

  const or = (...parts) => (parts.length === 1 ? parts[0] : { or: parts });
  const and = (...parts) => (parts.length === 1 ? parts[0] : { and: parts });
  const isNull = (column, yes = true) => ({ [column]: { isNull: yes } });

  /** Values that may stand for a column of this type in a filter, as JavaScript compares them with its values. */
  function fits(type, value) {
    switch (type) {
      case 'int': return (typeof value === 'number' && Number.isFinite(value)) || typeof value === 'bigint';
      case 'float': return typeof value === 'number' && !Number.isNaN(value);
      case 'decimal': return typeof value === 'number' && Number.isFinite(value);
      case 'string': return typeof value === 'string';
      case 'bool': return typeof value === 'boolean';
      case 'datetime': return value instanceof Date && !Number.isNaN(value.getTime());
      default: return false;
    }
  }

  /**
   * Turns a function into a filter: { filter (or null), exact, notes }. `columns`: the reader's columns. The filter lets
   * through every row the function keeps; `exact` when it keeps exactly those, null rows included. `notes` say what
   * wasn't translated, for explain().
   */
  function translate(fn, values, columns) {
    const { params, destructured, body } = readFunction(fn);
    const notes = [];
    if (!body) return { filter: null, exact: false, notes: ['the function was not read (a body of statements, or syntax this reader leaves to JavaScript)'] };
    const types = new Map(columns.map((c) => [c.name, c.type]));
    const row = params?.[0] ?? null;
    const valuesName = params?.[1] ?? null;

    /** The column a node names: row.name, row['name'], or a destructured name; else null. */
    function column(node) {
      if (node.kind === 'ident' && destructured?.has(node.name)) return node.name;
      if (node.kind !== 'member' || node.object.kind !== 'ident' || node.object.name !== row || !row) return null;
      const name = node.computed ? (node.property.kind === 'literal' && typeof node.property.value === 'string' ? node.property.value : null) : node.property;
      return name;
    }
    const known = (name) => types.has(name);

    /** A value the filter can use: a literal, -number, [values], new Date(literal), or $.name; else NOT (a symbol). */
    const NOT = Symbol('not a value');
    function value(node) {
      switch (node.kind) {
        case 'literal': return node.value;
        case 'unary':
          if (node.op === '-' && node.argument.kind === 'literal' && (typeof node.argument.value === 'number' || typeof node.argument.value === 'bigint')) return -node.argument.value;
          return NOT;
        case 'array': {
          const list = node.elements.map(value);
          return list.includes(NOT) ? NOT : list;
        }
        case 'new':
          if (node.callee.kind === 'ident' && node.callee.name === 'Date' && node.args.length === 1) {
            const arg = value(node.args[0]);
            if (typeof arg === 'string' || typeof arg === 'number') return new Date(arg);
          }
          return NOT;
        case 'member':
          if (!node.computed && node.object.kind === 'ident' && node.object.name === valuesName && valuesName && values && Object.hasOwn(values, node.property)) {
            return values[node.property];
          }
          if (node.object.kind === 'ident' && node.object.name === valuesName && valuesName) notes.push(`$.${node.computed ? '[…]' : node.property}: no such value was passed`);
          return NOT;
        default:
          return NOT;
      }
    }

    /** `col op value` as a filter. */
    function compare(op, name, v) {
      const type = types.get(name);
      if (v === null || v === undefined) {
        if (op === '===' || op === '==') return { filter: isNull(name), exact: op === '==' || v === null };
        if (op === '!==' || op === '!=') return { filter: isNull(name, false), exact: op === '!=' || v === null };
        return null;
      }
      if (!fits(type, v)) {
        notes.push(`${name} ${op} ${String(v)}: a ${type} column compared with a ${v instanceof Date ? 'date' : typeof v}`);
        return null;
      }
      const nullToo = js(op, null, v); // what JavaScript says for a null value: the filter must let those rows through too
      const withNull = (filter) => (nullToo ? or(filter, isNull(name)) : filter);
      if (type === 'decimal') {
        // Decimal values are text, which JavaScript compares with a number as a number: widen the bounds by one unit in
        // the last place where rounding could make them meet, and let the function decide.
        const n = Number(v);
        switch (op) {
          case '<': return { filter: withNull({ [name]: { lt: n } }), exact: false };
          case '>': return { filter: withNull({ [name]: { gt: n } }), exact: false };
          case '<=': return { filter: withNull({ [name]: { lte: nextUp(n) } }), exact: false };
          case '>=': return { filter: withNull({ [name]: { gte: nextDown(n) } }), exact: false };
          case '==': case '===': return { filter: { [name]: { gte: nextDown(n), lte: nextUp(n) } }, exact: false };
          default: return null; // != and !== keep nearly every row
        }
      }
      if (type === 'datetime' && op !== '<' && op !== '<=' && op !== '>' && op !== '>=') {
        // Dates are objects: === and == compare which object, so they never hold, and !== always does.
        if (op === '===' || op === '==') return { filter: { [name]: { eq: v } }, exact: false };
        return null;
      }
      const filter = RELATIONAL[op] ? { [name]: { [RELATIONAL[op]]: v } }
        : op === '===' || op === '==' ? { [name]: { eq: v } } : { [name]: { ne: v } };
      // Integers past 2^53 come back as BigInts, which === a number never equals.
      const exact = !(type === 'int' && typeof v === 'number' && !Number.isSafeInteger(v));
      return { filter: op === '!==' || op === '!=' ? or(filter, isNull(name)) : withNull(filter), exact };
    }

    /** A node that is true or false as a whole: { filter, exact } or null (not translated). */
    function test(node) {
      switch (node.kind) {
        case 'logical': {
          if (node.op === '&&') {
            const parts = [test(node.left), test(node.right)];
            const kept = parts.filter(Boolean);
            if (!kept.length) return null;
            return { filter: and(...kept.map((p) => p.filter)), exact: kept.length === 2 && kept.every((p) => p.exact) };
          }
          if (node.op === '||') {
            const left = test(node.left);
            const right = test(node.right);
            if (!left || !right) return null;
            return { filter: or(left.filter, right.filter), exact: left.exact && right.exact };
          }
          notes.push('??: left to JavaScript');
          return null;
        }
        case 'unary': {
          if (node.op !== '!') return null;
          const inner = test(node.argument);
          if (!inner?.exact) {
            if (inner) notes.push('!(…): its inside is not exactly a filter');
            return null;
          }
          return { filter: { not: inner.filter }, exact: true };
        }
        case 'binary': {
          if (!(node.op in FLIP)) return null;
          let name = column(node.left);
          let other = node.right;
          let op = node.op;
          if (name === null) {
            name = column(node.right);
            other = node.left;
            op = FLIP[node.op];
          }
          if (name === null) {
            notes.push(`a comparison without a column on one side (${describe(node)})`);
            return null;
          }
          if (!known(name)) {
            notes.push(`${name}: no such column`);
            return null;
          }
          const v = value(other);
          if (v === NOT) {
            if (other.kind === 'ident') notes.push(`${other.name}: a value from outside the function; pass it as the second argument to use it here`);
            else notes.push(`${name} ${node.op} …: the other side is not a plain value`);
            return null;
          }
          return compare(op, name, v);
        }
        case 'call':
          return call(node);
        default: {
          // A column on its own: truthy.
          const name = column(node);
          if (name === null) return null;
          if (!known(name)) {
            notes.push(`${name}: no such column`);
            return null;
          }
          switch (types.get(name)) {
            case 'bool': return { filter: { [name]: { eq: true } }, exact: true };
            case 'string': return { filter: { [name]: { ne: '' } }, exact: true };
            case 'int': return { filter: { [name]: { ne: 0 } }, exact: true };
            case 'decimal': case 'datetime': return { filter: isNull(name, false), exact: true }; // text and dates are always truthy
            default: return null;
          }
        }
      }
    }

    /** text.includes(v), text.startsWith(v), text.toLowerCase().includes(v), [..].includes(column). */
    function call(node) {
      const callee = node.callee;
      if (callee.kind !== 'member' || callee.computed || node.args.length !== 1) return null;
      const method = callee.property;
      if (method === 'includes' && column(node.args[0]) !== null) {
        const name = column(node.args[0]);
        const list = value(callee.object);
        if (!known(name) || !Array.isArray(list) || !list.every((v) => fits(types.get(name), v))) return null;
        const type = types.get(name);
        return { filter: { [name]: { in: list } }, exact: type === 'string' || type === 'int' || type === 'bool' };
      }
      if (method !== 'includes' && method !== 'startsWith') return null;
      let target = callee.object;
      let lower = false;
      if (target.kind === 'call' && target.callee.kind === 'member' && !target.callee.computed && target.args.length === 0
        && (target.callee.property === 'toLowerCase' || target.callee.property === 'toUpperCase')) {
        if (method !== 'includes') return null;
        lower = target.callee.property;
        target = target.callee.object;
      }
      const name = column(target);
      if (name === null || !known(name) || types.get(name) !== 'string') return null;
      const v = value(node.args[0]);
      if (typeof v !== 'string') return null;
      if (!lower) return { filter: { [name]: { [method === 'includes' ? 'contains' : 'startsWith']: v } }, exact: true };
      // Case-insensitive: exact when the text is already in the case the column is changed to.
      return { filter: { [name]: { icontains: v } }, exact: lower === 'toLowerCase' && v === v.toLowerCase() };
    }

    const result = test(body);
    if (!result) {
      if (!notes.length) notes.push(`the function (${describe(body)}) has no part that a filter can say`);
      return { filter: null, exact: false, notes };
    }
    return { filter: result.filter, exact: result.exact, notes };
  }

  /** A short text for a node, for notes. */
  function describe(node) {
    switch (node.kind) {
      case 'literal': return JSON.stringify(typeof node.value === 'bigint' ? `${node.value}n` : node.value) ?? 'undefined';
      case 'ident': return node.name;
      case 'member': return `${describe(node.object)}${node.optional ? '?.' : '.'}${node.computed ? `[${describe(node.property)}]` : node.property}`;
      case 'call': return `${describe(node.callee)}(…)`;
      case 'binary': case 'logical': return `${describe(node.left)} ${node.op} ${describe(node.right)}`;
      case 'unary': return `${node.op}${describe(node.argument)}`;
      default: return '…';
    }
  }

  /** For a key function `(t) => t.column`: the column's name; else null. */
  function columnKey(fn) {
    const { params, destructured, body } = readFunction(fn);
    if (!body) return null;
    if (body.kind === 'ident' && destructured?.has(body.name)) return body.name;
    if (body.kind === 'member' && !body.computed && body.object.kind === 'ident' && body.object.name === params?.[0]) return body.property;
    return null;
  }

  // The queries (js/src/query.js): from(reader) is awaited here, as the reader is; in-memory sequences (arrays, the
  // groups groupBy makes, the matches groupJoin gives) are not, so `rows.sum((x) => x.amount)` inside a group gives a
  // number.
  const isQueryReader = (source) => source !== null && typeof source === 'object' && typeof source.find === 'function' && Array.isArray(source.columns) && typeof source.count === 'function';
  const queryFail = (message) => new JazminValidationError(`Query: ${message}`);
  const queryFn = (f, what) => {
    if (typeof f !== 'function') throw queryFail(`${what} must be a function`);
    return f;
  };
  const queryCount = (n, what) => {
    if (!Number.isSafeInteger(n) || n < 0) throw queryFail(`${what} must be a non-negative integer`);
    return n;
  };

  /** A key's identity for joins and groups: equal values (dates, big integers, objects of values) give equal keys. */
  function queryKeyOf(value) {
    if (value === null || value === undefined) return 'null';
    if (value instanceof Date) return `d${value.getTime()}`;
    switch (typeof value) {
      case 'string': return `s${value}`;
      case 'number': return `n${value}`;
      case 'bigint': return `n${value}`;
      case 'boolean': return `b${value}`;
      default:
        if (Array.isArray(value)) return `[${value.map(queryKeyOf).join(',')}]`;
        if (value instanceof Uint8Array) return `x${[...value].map((b) => b.toString(16).padStart(2, '0')).join('')}`;
        return `{${Object.keys(value).sort().map((k) => `${JSON.stringify(k)}:${queryKeyOf(value[k])}`).join(',')}}`;
    }
  }

  function compareValues(a, b, decimal = false) {
    if (a === b) return 0;
    if (a === null || a === undefined) return -1;
    if (b === null || b === undefined) return 1;
    if (decimal) return compareDecimalKeys(decimalKeyOf(String(a)), decimalKeyOf(String(b)));
    if (a instanceof Date && b instanceof Date) return a.getTime() - b.getTime();
    return a < b ? -1 : a > b ? 1 : 0;
  }

  const QUERY_DECIMAL = /^-?\d+(\.\d+)?$/;
  const numericValue = (v) => (typeof v === 'number' ? v : Number(v));

  /** orderBy and its thenBy steps as one sort; a key that is a decimal column (before rows are reshaped) sorts exactly. */
  function querySorts(steps, reader) {
    const out = [];
    let shaped = false;
    for (const step of steps) {
      if (step.op === 'order') {
        const name = !shaped && reader ? columnKey(step.fn) : null;
        const decimal = name !== null && reader.columns.find((c) => c.name === name)?.type === 'decimal';
        const key = { fn: step.fn, desc: step.desc, decimal };
        if (step.then && out.at(-1)?.op === 'sort') out.at(-1).keys.push(key);
        else out.push({ op: 'sort', keys: [key] });
        continue;
      }
      if (step.op === 'select' || step.op === 'join' || step.op === 'groupJoin' || step.op === 'groupBy') shaped = true;
      out.push(step);
    }
    return out;
  }

  function sortQueryRows(list, step) {
    const keyed = list.map((row, i) => ({ row, i, values: step.keys.map((k) => k.fn(row)) }));
    keyed.sort((a, b) => {
      for (let k = 0; k < step.keys.length; k++) {
        const c = compareValues(a.values[k], b.values[k], step.keys[k].decimal);
        if (c !== 0) return step.keys[k].desc ? -c : c;
      }
      return a.i - b.i;
    });
    return keyed.map((x) => x.row);
  }

  /** The steps of a query, shared by the in-memory and the reader's queries. */
  class QueryBase {
    constructor(source, steps, key) {
      Object.defineProperty(this, '_source', { value: source });
      Object.defineProperty(this, '_steps', { value: steps });
      if (key !== undefined) this.key = key;
    }

    _with(step) {
      return new this.constructor(this._source, [...this._steps, step]);
    }

    where(predicate, values) {
      return this._with({ op: 'where', fn: queryFn(predicate, 'where'), values });
    }

    select(selector) {
      return this._with({ op: 'select', fn: queryFn(selector, 'select') });
    }

    orderBy(key) {
      return this._with({ op: 'order', fn: queryFn(key, 'orderBy'), desc: false, then: false });
    }

    orderByDescending(key) {
      return this._with({ op: 'order', fn: queryFn(key, 'orderByDescending'), desc: true, then: false });
    }

    thenBy(key) {
      if (this._steps.at(-1)?.op !== 'order') throw queryFail('thenBy follows orderBy or orderByDescending');
      return this._with({ op: 'order', fn: queryFn(key, 'thenBy'), desc: false, then: true });
    }

    thenByDescending(key) {
      if (this._steps.at(-1)?.op !== 'order') throw queryFail('thenByDescending follows orderBy or orderByDescending');
      return this._with({ op: 'order', fn: queryFn(key, 'thenByDescending'), desc: true, then: true });
    }

    /** The rows in the other order; after the where functions (or the file's own order) the reader reads last first. */
    reverse() {
      return this._with({ op: 'reverse' });
    }

    skip(n) {
      return this._with({ op: 'skip', n: queryCount(n, 'skip') });
    }

    take(n) {
      return this._with({ op: 'take', n: queryCount(n, 'take') });
    }

    join(inner, outerKey, innerKey, result) {
      return this._with({ op: 'join', inner: asQuery(inner), outerKey: queryFn(outerKey, 'join'), innerKey: queryFn(innerKey, 'join'), fn: queryFn(result, 'join') });
    }

    groupJoin(inner, outerKey, innerKey, result) {
      return this._with({ op: 'groupJoin', inner: asQuery(inner), outerKey: queryFn(outerKey, 'groupJoin'), innerKey: queryFn(innerKey, 'groupJoin'), fn: queryFn(result, 'groupJoin') });
    }

    groupBy(key, result) {
      return this._with({ op: 'groupBy', key: queryFn(key, 'groupBy'), fn: result === undefined ? null : queryFn(result, 'groupBy') });
    }
  }

  /** A query over rows in memory (an array, a group): it runs at once. */
  class MemoryQuery extends QueryBase {
    *[Symbol.iterator]() {
      let rows = this._source;
      for (const step of querySorts(this._steps, null)) rows = MEMORY_STEPS[step.op](rows, step);
      yield* rows;
    }

    toArray() {
      return [...this];
    }

    count(predicate) {
      let n = 0;
      for (const _ of predicate === undefined ? this : this.where(predicate)) n++; // eslint-disable-line no-unused-vars
      return n;
    }

    any(predicate) {
      for (const _ of (predicate === undefined ? this : this.where(predicate)).take(1)) return true; // eslint-disable-line no-unused-vars
      return false;
    }

    first(predicate) {
      for (const row of (predicate === undefined ? this : this.where(predicate)).take(1)) return row;
      throw queryFail('first() found no rows');
    }

    firstOrDefault(predicate, fallback = null) {
      for (const row of (predicate === undefined ? this : this.where(predicate)).take(1)) return row;
      return fallback;
    }

    sum(selector) {
      return sumOf(selector === undefined ? this : this.select(queryFn(selector, 'sum')));
    }

    min(selector) {
      return extremeOf(selector === undefined ? this : this.select(queryFn(selector, 'min')), -1);
    }

    max(selector) {
      return extremeOf(selector === undefined ? this : this.select(queryFn(selector, 'max')), 1);
    }

    average(selector) {
      return averageOf(selector === undefined ? this : this.select(queryFn(selector, 'average')));
    }

    explain() {
      return { filter: null, exact: true, columns: null, offset: 0, limit: null, fileOrder: false, reverse: false, inMemory: querySorts(this._steps, null).map((s) => s.op), notes: [] };
    }
  }

  function sumOf(values) {
    let total = 0;
    for (const v of values) if (v !== null && v !== undefined) total += numericValue(v);
    return total;
  }

  function extremeOf(values, sign) {
    let best = null;
    for (const v of values) {
      if (v === null || v === undefined) continue;
      const decimal = typeof v === 'string' && typeof best === 'string' && QUERY_DECIMAL.test(v) && QUERY_DECIMAL.test(best);
      if (best === null || compareValues(v, best, decimal) * sign > 0) best = v;
    }
    return best;
  }

  function averageOf(values) {
    let total = 0;
    let n = 0;
    for (const v of values) {
      if (v === null || v === undefined) continue;
      total += numericValue(v);
      n++;
    }
    return n ? total / n : null;
  }

  const MEMORY_STEPS = {
    *where(rows, step) {
      for (const row of rows) if (step.fn(row, step.values)) yield row;
    },
    *select(rows, step) {
      let i = 0;
      for (const row of rows) yield step.fn(row, i++);
    },
    sort(rows, step) {
      return sortQueryRows([...rows], step);
    },
    reverse(rows) {
      return [...rows].reverse();
    },
    *skip(rows, step) {
      let left = step.n;
      for (const row of rows) {
        if (left > 0) left--;
        else yield row;
      }
    },
    *take(rows, step) {
      if (step.n === 0) return;
      let left = step.n;
      for (const row of rows) {
        yield row;
        if (--left === 0) return;
      }
    },
    *join(rows, step) {
      const byKey = memoryLookup(step.inner, step.innerKey);
      for (const row of rows) for (const match of byKey.get(queryKeyOf(step.outerKey(row))) ?? []) yield step.fn(row, match);
    },
    *groupJoin(rows, step) {
      const byKey = memoryLookup(step.inner, step.innerKey);
      for (const row of rows) yield step.fn(row, new MemoryQuery(byKey.get(queryKeyOf(step.outerKey(row))) ?? [], []));
    },
    *groupBy(rows, step) {
      for (const [key, list] of groupRows(rows, step.key)) {
        const group = new MemoryQuery(list, [], key);
        yield step.fn ? step.fn(key, group) : group;
      }
    },
  };

  function memoryLookup(inner, key) {
    if (inner instanceof ReaderQuery) throw queryFail("a join in memory can't wait for a file's rows: start the query from the file, or join await inner.toArray()");
    const byKey = new Map();
    for (const row of inner) {
      const id = queryKeyOf(key(row));
      const list = byKey.get(id);
      if (list) list.push(row);
      else byKey.set(id, [row]);
    }
    return byKey;
  }

  function groupRows(rows, key) {
    const groups = new Map();
    for (const row of rows) {
      const k = key(row);
      const id = queryKeyOf(k);
      let group = groups.get(id);
      if (!group) groups.set(id, (group = [k, []]));
      group[1].push(row);
    }
    return groups.values();
  }

  /** A query over a table of a file: what the reader can do, it does; the rest runs here. Awaited. */
  class ReaderQuery extends QueryBase {
    _only(names) {
      const q = new ReaderQuery(this._source, this._steps);
      Object.defineProperty(q, '_want', { value: names });
      return q;
    }

    /** As the library's: leading where functions as one filter, the file's order, offset and limit, the columns read. */
    _plan(terminal) {
      const reader = this._source;
      const steps = this._steps;
      const plan = { filter: null, exact: true, notes: [], select: null, offset: 0, limit: Infinity, fileOrder: false, reverse: false, rest: [] };
      let k = 0;
      const filters = [];
      const checks = [];
      for (; k < steps.length && steps[k].op === 'where'; k++) {
        const t = translate(steps[k].fn, steps[k].values, reader.columns);
        plan.notes.push(...t.notes);
        if (t.filter) filters.push(t.filter);
        if (!t.exact) checks.push(steps[k]);
      }
      plan.filter = filters.length === 0 ? null : filters.length === 1 ? filters[0] : { and: filters };
      plan.exact = checks.length === 0;
      const sortedBy = reader.sortedBy ?? [];
      let j = k;
      let inOrder = true;
      for (let s = 0; j < steps.length && steps[j].op === 'order' && (j === k || steps[j].then); j++, s++) {
        if (steps[j].desc || columnKey(steps[j].fn) !== sortedBy[s]) inOrder = false;
      }
      if (j > k && inOrder) {
        plan.fileOrder = true;
        k = j;
      }
      // The file's order backwards: the reader reads last first.
      if (steps[k]?.op === 'reverse') {
        plan.reverse = true;
        plan.fileOrder = true;
        k++;
      }
      let rest = steps.slice(k);
      let r = 0;
      if (plan.exact) {
        for (; r < rest.length && (rest[r].op === 'skip' || rest[r].op === 'take'); r++) {
          if (rest[r].op === 'skip') {
            const n = Math.min(rest[r].n, plan.limit);
            plan.offset += n;
            plan.limit -= n;
          } else {
            plan.limit = Math.min(plan.limit, rest[r].n);
          }
        }
      }
      rest = querySorts([...checks, ...rest.slice(r)], reader);
      plan.rest = rest.map((step) => {
        if (step.op !== 'join' || !(step.inner instanceof ReaderQuery)) return step;
        const key = columnsRead(step.innerKey);
        const result = columnsRead(step.fn, 1);
        return key === '*' || result === '*' ? step : { ...step, inner: step.inner._only(new Set([...key, ...result])) };
      });
      plan.select = queryColumns(plan.rest, terminal, reader, this._want ?? null);
      return plan;
    }

    async *_rows(terminal) {
      const plan = this._plan(terminal);
      const options = {
        ...(plan.select ? { select: plan.select } : {}), ...(plan.offset ? { offset: plan.offset } : {}), ...(plan.limit !== Infinity ? { limit: plan.limit } : {}),
        ...(plan.reverse ? { reverse: true } : {}),
      };
      let rows = plan.limit === 0 ? [] : this._source.find(plan.filter, options);
      for (const step of plan.rest) rows = READER_STEPS[step.op](rows, step);
      yield* rows;
    }

    [Symbol.asyncIterator]() {
      return this._rows(null)[Symbol.asyncIterator]();
    }

    async toArray() {
      const out = [];
      for await (const row of this) out.push(row);
      return out;
    }

    async count(predicate) {
      if (predicate !== undefined) return this.where(predicate).count();
      const plan = this._plan('count');
      if (plan.rest.length === 0) {
        if (plan.limit === 0) return 0;
        const total = await this._source.count(plan.filter);
        return Math.max(0, Math.min(plan.limit, total - plan.offset));
      }
      let n = 0;
      for await (const _ of this._rows('count')) n++; // eslint-disable-line no-unused-vars
      return n;
    }

    async any(predicate) {
      for await (const _ of (predicate === undefined ? this : this.where(predicate)).take(1)) return true; // eslint-disable-line no-unused-vars
      return false;
    }

    async first(predicate) {
      for await (const row of (predicate === undefined ? this : this.where(predicate)).take(1)) return row;
      throw queryFail('first() found no rows');
    }

    async firstOrDefault(predicate, fallback = null) {
      for await (const row of (predicate === undefined ? this : this.where(predicate)).take(1)) return row;
      return fallback;
    }

    async _values(selector, what) {
      const out = [];
      for await (const v of (selector === undefined ? this : this.select(queryFn(selector, what)))._rows('values')) out.push(v);
      return out;
    }

    async sum(selector) {
      return sumOf(await this._values(selector, 'sum'));
    }

    async min(selector) {
      return extremeOf(await this._values(selector, 'min'), -1);
    }

    async max(selector) {
      return extremeOf(await this._values(selector, 'max'), 1);
    }

    async average(selector) {
      return averageOf(await this._values(selector, 'average'));
    }

    explain() {
      const plan = this._plan(null);
      return {
        filter: plan.filter,
        exact: plan.exact,
        columns: plan.select ?? this._source.columns.map((c) => c.name),
        offset: plan.offset,
        limit: plan.limit === Infinity ? null : plan.limit,
        fileOrder: plan.fileOrder,
        reverse: plan.reverse,
        inMemory: plan.rest.map((s) => s.op),
        notes: [...new Set(plan.notes)],
      };
    }
  }

  function queryColumns(rest, terminal, reader, want) {
    const names = new Set();
    let all = false;
    const add = (read) => {
      if (read === '*') all = true;
      else for (const n of read) names.add(n);
    };
    let shaped = false;
    for (const step of rest) {
      if (shaped) break;
      switch (step.op) {
        case 'where': add(columnsRead(step.fn)); break;
        case 'sort': for (const k of step.keys) add(columnsRead(k.fn)); break;
        case 'select': add(columnsRead(step.fn)); shaped = true; break;
        case 'join': case 'groupJoin': add(columnsRead(step.outerKey)); add(columnsRead(step.fn)); shaped = true; break;
        case 'groupBy': add(columnsRead(step.key)); all = true; shaped = true; break;
        default: break;
      }
    }
    if (!shaped && terminal !== 'count') {
      if (want) add(want);
      else all = true;
    }
    if (all) return null;
    const columns = reader.columns.map((c) => c.name).filter((n) => names.has(n));
    return columns.length ? columns : [reader.columns[0].name];
  }

  async function readerLookup(inner, key) {
    const byKey = new Map();
    for await (const row of inner) {
      const id = queryKeyOf(key(row));
      const list = byKey.get(id);
      if (list) list.push(row);
      else byKey.set(id, [row]);
    }
    return byKey;
  }

  const READER_STEPS = {
    async *where(rows, step) {
      for await (const row of rows) if (step.fn(row, step.values)) yield row;
    },
    async *select(rows, step) {
      let i = 0;
      for await (const row of rows) yield step.fn(row, i++);
    },
    async *sort(rows, step) {
      const list = [];
      for await (const row of rows) list.push(row);
      yield* sortQueryRows(list, step);
    },
    async *reverse(rows) {
      const list = [];
      for await (const row of rows) list.push(row);
      yield* list.reverse();
    },
    async *skip(rows, step) {
      let left = step.n;
      for await (const row of rows) {
        if (left > 0) left--;
        else yield row;
      }
    },
    async *take(rows, step) {
      if (step.n === 0) return;
      let left = step.n;
      for await (const row of rows) {
        yield row;
        if (--left === 0) return;
      }
    },
    async *join(rows, step) {
      const byKey = await readerLookup(step.inner, step.innerKey);
      for await (const row of rows) for (const match of byKey.get(queryKeyOf(step.outerKey(row))) ?? []) yield step.fn(row, match);
    },
    async *groupJoin(rows, step) {
      const byKey = await readerLookup(step.inner, step.innerKey);
      for await (const row of rows) yield step.fn(row, new MemoryQuery(byKey.get(queryKeyOf(step.outerKey(row))) ?? [], []));
    },
    async *groupBy(rows, step) {
      const list = [];
      for await (const row of rows) list.push(row);
      for (const [key, members] of groupRows(list, step.key)) {
        const group = new MemoryQuery(members, [], key);
        yield step.fn ? step.fn(key, group) : group;
      }
    },
  };

  const asQuery = (source) => (source instanceof QueryBase ? source : queryFrom(source));

  /**
   * A query over a table of a file (awaited: await from(reader).where(…).toArray(), for await … of) or rows in memory
   * (at once). As the library's from() (docs/design/js-queries.md).
   */
  function queryFrom(source) {
    if (isQueryReader(source)) return new ReaderQuery(source, []);
    if (source !== null && typeof source === 'object' && typeof source[Symbol.iterator] === 'function') return new MemoryQuery(source, []);
    throw queryFail('from() takes a reader, or something iterable such as an array');
  }

  const API_QUERIES = { from: queryFrom };

  // ---- publisher signatures (spec 6.9) --------------------------------------------------------------------------
  // The library's verifyPublisher (js/src/publisher.js) on the browser's own crypto (WebCrypto): who published a file,
  // that it hasn't changed, its signed facts and code, and its status. The file is never loaded whole: bytes [0, B)
  // are hashed in 1 MiB slices with the SHA-256 below (WebCrypto hashes only whole buffers). CI checks it gives the
  // results spec/fixtures/publisher/expected.json names, as the library does.

  // SmithSoft's roots (spec 6.9.4), as base64 DER: none yet; added when SmithSoft's certification service
  // launches. Only a test build (made by
  // js/scripts/publisher-test-build.mjs for the tests and the demo gallery) has other roots, and its results say so.
  // `at`: the time to verify at, null for now (a test build may fix it).
  const PUBLISHER_TRUST = Object.freeze({ roots: Object.freeze([]), arc: null, test: false, at: null });

  const PS_FOOTER = 16;
  const PS_CHUNK = 1 << 20;
  const PS_STATUSES = new Set(['valid', 'revoked', 'withdrawn', 'superseded']);
  const PS_OID = Object.freeze({
    ecPublicKey: '1.2.840.10045.2.1', p256: '1.2.840.10045.3.1.7', p384: '1.3.132.0.34',
    ecdsaSha256: '1.2.840.10045.4.3.2', ecdsaSha384: '1.2.840.10045.4.3.3', sha256: '2.16.840.1.101.3.4.2.1',
    basicConstraints: '2.5.29.19', keyUsage: '2.5.29.15', extKeyUsage: '2.5.29.37', policies: '2.5.29.32',
    subjectKeyId: '2.5.29.14', authorityKeyId: '2.5.29.35', subjectAltName: '2.5.29.17', timeStamping: '1.3.6.1.5.5.7.3.8',
    signedData: '1.2.840.113549.1.7.2', tstInfo: '1.2.840.113549.1.9.16.1.4', contentType: '1.2.840.113549.1.9.3',
    messageDigest: '1.2.840.113549.1.9.4', signingCertificateV2: '1.2.840.113549.1.9.16.2.47',
    commonName: '2.5.4.3', country: '2.5.4.6', organization: '2.5.4.10', organizationIdentifier: '2.5.4.97',
  });

  /**
   * Verifies a file's publisher signature (spec 6.9.8). `input`: a File, Blob, ArrayBuffer, Uint8Array or { size, read }.
   * options: { key } (jzk1-... or jza1-...) or { password } to read an encrypted file's facts, { revocationList },
   * { statusAnswer: { answer, nonce } }. Trusts only the built-in roots.
   */
  async function verifyPublisher(input, options = {}) {
    const opts = await publisherOptions(options ?? {});
    const ctx = { ids: publisherIds(PUBLISHER_TRUST.arc), roots: [], at: PUBLISHER_TRUST.at ?? Date.now(), issued: new WeakMap() };
    for (const root of PUBLISHER_TRUST.roots) ctx.roots.push(certificateOf(base64ToBytes(root)));
    const result = await verifyBlock(sourceOf(input), opts, ctx, input instanceof Uint8Array || input instanceof ArrayBuffer);
    return PUBLISHER_TRUST.test ? { ...result, test: true } : result;
  }

  async function publisherOptions({ key, password, revocationList, statusAnswer }) {
    if (password !== undefined && typeof password !== 'string') throw new JazminValidationError('password must be a string');
    if (revocationList !== undefined && typeof revocationList !== 'string') throw new JazminValidationError('revocationList must be a compact JWS string');
    if (statusAnswer !== undefined && (typeof statusAnswer?.answer !== 'string' || typeof statusAnswer?.nonce !== 'string')) {
      throw new JazminValidationError('statusAnswer must be { answer, nonce } (strings)');
    }
    return {
      key: key === undefined || key === null ? null : await parseKey(key), password, revocationList: revocationList?.trim(),
      statusAnswer: statusAnswer && { answer: statusAnswer.answer.trim(), nonce: statusAnswer.nonce },
    };
  }

  const publisherIds = (arc) => (arc ? { policy: `${arc}.1`, signing: `${arc}.2`, status: `${arc}.3`, kind: `${arc}.5`, log: `${arc}.6` } : null);

  async function verifyBlock(source, opts, ctx, inMemory) {
    const { size } = source;
    const read = (offset, length) => source.read(offset, length);
    // A browser never takes a shared file's master key, whatever the result would be (as open()).
    if (opts.key?.kind === 'owner' && size >= PREAMBLE && view(await read(0, PREAMBLE)).getUint16(4, true) & FLAG_ACCESS) {
      throw Object.assign(new JazminKeyError(MASTER_KEY_REFUSED), { masterKeyRefused: true });
    }
    // A file whose last bytes are not a valid trailer is not a valid file, and isn't verified (6.9.1).
    const t = size >= PREAMBLE + TRAILER ? await publisherTrailer(read, size) : null;
    if (!t) return publisherEmpty('not-verified', 'not-a-valid-file');
    // 1. the block, its CRC, version and coverage
    const found = await findPublisherBlock(read, t);
    if (found.problem) return publisherEmpty('invalid', 'block');
    if (!found.block) return publisherEmpty('none');
    const block = found.block;
    let doc;
    try {
      doc = signedDocumentOf(block.signed);
    } catch {
      return publisherEmpty('invalid', 'block');
    }
    if (doc.version !== 1) return publisherEmpty('invalid', 'block');
    const trailerStart = size - TRAILER;
    const headerEnd = t.header.offset + t.header.length;
    const sections = t.signature.length > 0
      ? headerEnd === t.signature.offset && t.signature.offset + t.signature.length === trailerStart
      : headerEnd === trailerStart;
    // Every section the trailer points to lies in a covered range (6.9.1): the key slots before the block.
    if (!sections || (t.keySlots.length > 0 && t.keySlots.offset + t.keySlots.length > block.b)) return publisherEmpty('changed', 'coverage');

    // 2. D and the file id
    const preamble = await read(0, PREAMBLE);
    const fileId = preamble.slice(8, 24);
    const d = await sha256(utf8.encode('JAZMIN/1/publisher-file'), fileId, await hashRange(read, 0, block.b, inMemory),
      await hashRange(read, t.header.offset, t.header.length, inMemory), await hashRange(read, t.signature.offset, t.signature.length, inMemory));
    if (!equal(doc.fileId, fileId) || !equal(doc.fileDigest, d)) return publisherEmpty('changed', 'digest');

    // 3. algorithms entry for entry, the publisher first, and each signature this reader knows
    const sigs = block.signatures;
    if (sigs.length === 0 || sigs.length !== doc.algorithms.length || sigs.some((s, i) => s.algorithm !== doc.algorithms[i])) return publisherEmpty('invalid', 'algorithms');
    if (sigs[0].role !== 'publisher' || sigs.some((s, i) => i > 0 && s.role !== 'cosigner') || sigs[0].algorithm !== 'ES256') return publisherEmpty('invalid', 'algorithms');
    let certs;
    let pool;
    try {
      certs = sigs.map((s) => s.certificates.map(certificateOf));
      pool = [...certs.flat(), ...block.certificates.map(certificateOf)];
    } catch {
      return publisherEmpty('invalid', 'chain');
    }
    const message = concat(utf8.encode('JAZMIN/1/publisher'), block.signed);
    const checked = [];
    for (let i = 0; i < sigs.length; i++) {
      if (sigs[i].algorithm !== 'ES256') continue; // reserved algorithms (ML-DSA-65) aren't known yet
      if (certs[i].length === 0) return publisherEmpty('invalid', 'chain');
      if (!(await ecdsaVerifies(certs[i][0], 'SHA-256', message, sigs[i].value))) return publisherEmpty('invalid', 'signature');
      checked.push({ sig: sigs[i], chain: await checkChain(ctx, certs[i], ctx.ids?.signing) });
    }
    // "signed": the publisher's certificate doesn't chain to a trusted root. No name, facts or code.
    if (!checked[0].chain.trusted) return publisherEmpty('signed');

    // 4. each chain, timestamp (inside the chain's validity) and log receipt
    const times = [];
    for (const { sig, chain } of checked) {
      if (!chain.trusted || chain.problem) return publisherEmpty('invalid', 'chain');
      const at = await timestampOf(ctx, sig.timestamp, sig.value, pool);
      if (at === null || !validAt(chain, at)) return publisherEmpty('invalid', 'timestamp');
      const entry = concat(utf8.encode('JAZMIN/1/log'), await sha256(block.signed), await sha256(sig.value));
      if ((await receiptIndex(ctx, sig.logReceipt, entry, pool, at)) < 0) return publisherEmpty('invalid', 'log');
      times.push(at);
    }

    // 5. revocation: per certificate, the most recent statement held (6.9.5). Status answers are about the publisher's.
    const publisher = checked[0].chain;
    const expect = { d: bytesToBase64Url(d), code: doc.code, certificate: await certificateName(publisher) };
    const stored = block.status ? await statusAnswerOf(ctx, block.status, pool, { ...expect, nonce: expect.d }) : null;
    const online = opts.statusAnswer ? await statusAnswerOf(ctx, opts.statusAnswer.answer, pool, { ...expect, nonce: opts.statusAnswer.nonce }) : null;
    const list = opts.revocationList ? await revocationListOf(ctx, opts.revocationList) : null;
    let checkedAt = null;
    for (let i = 0; i < checked.length; i++) {
      const statements = [];
      if (i === 0 && stored) statements.push(stored);
      if (list) statements.push({ time: list.issued, revokedFrom: list.revoked.get(await certificateName(checked[i].chain)) ?? null });
      if (i === 0 && online) statements.push(online);
      if (statements.length === 0) continue;
      const newest = statements.reduce((a, b) => (b.time > a.time ? b : a));
      if (i === 0) checkedAt = newest.time;
      if (newest.revokedFrom !== null && newest.revokedFrom <= times[i]) return publisherEmpty('invalid', 'revoked');
    }

    // 6. the facts, with a key that reads the header (or in a file that isn't encrypted)
    const flags = view(preamble).getUint16(4, true);
    const encrypted = (flags & FLAG_ENCRYPTED) !== 0;
    let facts = null;
    if (doc.factsDigest.length > 0) {
      let plain = encrypted ? null : block.facts;
      if (encrypted && (opts.key || opts.password)) {
        const opened = await openFacts(read, t, preamble, opts, block.facts);
        if (opened === false) return publisherEmpty('invalid', 'facts');
        plain = opened;
      }
      if (plain) {
        if (!equal(await sha256(plain), doc.factsDigest)) return publisherEmpty('invalid', 'facts');
        facts = factsOf(plain.subarray(16));
        if (!facts) return publisherEmpty('invalid', 'facts');
      }
    }

    // Withdrawn or superseded: only status answers say so, the most recent of them.
    let status = 'certified';
    const answers = [stored, online].filter(Boolean);
    if (answers.length) {
      const newest = answers.reduce((a, b) => (b.time > a.time ? b : a));
      if ((newest.status === 'withdrawn' || newest.status === 'superseded') && newest.from <= ctx.at) status = newest.status;
    }
    return {
      status,
      reason: null,
      ...identityOf(publisher.leaf, ctx.ids),
      code: doc.code,
      documentKind: doc.kind,
      credential: doc.credential,
      signedAt: isoTime(doc.signedAt),
      timestamp: isoTime(times[0]),
      cosigners: checked.slice(1).map((c) => identityOf(c.chain.leaf, ctx.ids)),
      facts,
      factsNeedKey: encrypted,
      statusAnswer: stored ? { status: stored.status, from: stored.from === null ? null : isoTime(stored.from) } : null,
      checkedAt: checkedAt === null ? null : isoTime(checkedAt),
    };
  }

  function publisherEmpty(status, reason = null) {
    return {
      status, reason, name: null, organization: null, registration: null, country: null, domain: null, kind: null, code: null,
      documentKind: null, credential: null, signedAt: null, timestamp: null, cosigners: [], facts: null, factsNeedKey: false,
      statusAnswer: null, checkedAt: null,
    };
  }

  // ---- the file: trailer, block, messages ----

  /** A valid trailer at the file's end (4.2), after the magic in the preamble, or null. */
  async function publisherTrailer(read, size) {
    if (fromUtf8.decode(await read(0, 4)) !== 'JZM1') return null;
    const raw = await read(size - TRAILER, TRAILER);
    const v = view(raw);
    if (fromUtf8.decode(raw.subarray(40, 44)) !== 'JZM1' || crc32(raw.subarray(0, 36)) !== v.getUint32(36, true)) return null;
    const header = { offset: Number(v.getBigUint64(0, true)), length: v.getUint32(8, true) };
    const keySlots = { offset: Number(v.getBigUint64(12, true)), length: v.getUint32(20, true) };
    const signature = { offset: Number(v.getBigUint64(24, true)), length: v.getUint32(32, true) };
    const last = Math.max(header.offset + header.length, signature.offset + signature.length);
    return header.offset >= PREAMBLE && last === size - TRAILER ? { header, keySlots, signature } : null;
  }

  /** Step 1: the block before the header. `problem`: the magic is there, but the block is damaged (invalid). */
  async function findPublisherBlock(read, t) {
    const h = t.header.offset;
    if (h < PREAMBLE + PS_FOOTER) return {};
    const footer = await read(h - PS_FOOTER, PS_FOOTER);
    if (fromUtf8.decode(footer.subarray(12)) !== 'JZPS') return {};
    const v = view(footer);
    const length = v.getUint32(0, true);
    const b = h - PS_FOOTER - length;
    if (b < PREAMBLE) return { problem: 'the payload would start inside the preamble' };
    if (v.getUint16(8, true) !== 1) return { problem: 'unknown version' };
    if (v.getUint16(10, true) !== 0) return { problem: 'non-zero reserved' };
    const payload = await read(b, length);
    if (crc32(payload) !== v.getUint32(4, true)) return { problem: 'CRC' };
    try {
      return { block: { ...publisherSignaturesOf(payload), b } };
    } catch {
      return { problem: 'not a PublisherSignatures' };
    }
  }

  function publisherSignaturesOf(bytes) {
    const m = { signed: new Uint8Array(0), signatures: [], facts: new Uint8Array(0), status: '', certificates: [] };
    readMessage(bytes, (field, v) => {
      if (field === 1) m.signed = bytesOf(v);
      else if (field === 2) m.signatures.push(publisherSignatureOf(bytesOf(v)));
      else if (field === 3) m.facts = bytesOf(v);
      else if (field === 4) m.status = text(v);
      else if (field === 5) m.certificates.push(bytesOf(v));
    });
    return m;
  }

  function publisherSignatureOf(bytes) {
    const s = { algorithm: '', value: new Uint8Array(0), certificates: [], role: '', timestamp: new Uint8Array(0), logReceipt: '' };
    readMessage(bytes, (field, v) => {
      if (field === 1) s.algorithm = text(v);
      else if (field === 2) s.value = bytesOf(v);
      else if (field === 3) s.certificates.push(bytesOf(v));
      else if (field === 4) s.role = text(v);
      else if (field === 5) s.timestamp = bytesOf(v);
      else if (field === 6) s.logReceipt = text(v);
    });
    return s;
  }

  function signedDocumentOf(bytes) {
    const d = { version: 0, fileId: new Uint8Array(0), fileDigest: new Uint8Array(0), code: '', kind: '', factsDigest: new Uint8Array(0), algorithms: [], credential: '', signedAt: 0 };
    readMessage(bytes, (field, v) => {
      if (field === 1) d.version = num(v);
      else if (field === 2) d.fileId = bytesOf(v);
      else if (field === 3) d.fileDigest = bytesOf(v);
      else if (field === 4) d.code = text(v);
      else if (field === 5) d.kind = text(v);
      else if (field === 6) d.factsDigest = bytesOf(v);
      else if (field === 7) d.algorithms.push(text(v));
      else if (field === 8) d.credential = text(v);
      else if (field === 9) d.signedAt = num(v);
    });
    return d;
  }

  /** SHA-256 of bytes [offset, offset + length): WebCrypto for a small range, else in 1 MiB slices. */
  async function hashRange(read, offset, length, inMemory) {
    if (length <= PS_CHUNK || inMemory) return sha256(await read(offset, length));
    const hash = sha256Stream();
    for (let at = 0; at < length; at += PS_CHUNK) hash.update(await read(offset + at, Math.min(PS_CHUNK, length - at)));
    return hash.digest();
  }

  // ---- facts (6.9.3) ----

  /**
   * The facts of an encrypted file: their bytes, null when the key can't read the header (a wrong key or password, or a
   * key without a slot), or false when the key reads the header but not the facts.
   */
  async function openFacts(read, t, preamble, { key, password }, stored) {
    const flags = view(preamble).getUint16(4, true);
    const fileId = preamble.slice(8, 24);
    const salt = preamble.slice(24, 56);
    let ikm;
    let readsHeader = null; // key and password files: whether the key reads the header, asked only when the facts fail
    try {
      if (flags & FLAG_ACCESS) {
        if (password !== undefined || !key || !t.keySlots.length) return null;
        const id = await slotId(key.secret);
        const page = findPage(plainPayload(await read(t.keySlots.offset, t.keySlots.length)), id);
        if (!page) return null;
        const pageSection = await read(page.offset, page.length);
        if (!equal(await sha256(pageSection), page.digest)) return null;
        const slot = findSlot(plainPayload(pageSection), id);
        if (!slot || slot.online) return null; // an online slot needs an unlock token
        const kek = await hkdf(key.secret, salt, 'JAZMIN/1/slot');
        const bundle = parseJson(fromUtf8.decode(await decrypt(kek, slot.sealed, concat(fileId, id))), 'A key slot', true);
        if (typeof bundle.header !== 'string') return null;
        ikm = base64ToBytes(bundle.header); // H: the slot opened, so this key reads the header
      } else {
        if (key?.kind === 'access') return null;
        if (password !== undefined) {
          const iterations = view(preamble).getUint32(56, true);
          if (!(flags & FLAG_PASSWORD) || iterations < MIN_KDF_ITERATIONS || iterations > MAX_KDF_ITERATIONS) return null;
          ikm = await pbkdf2(password, salt, iterations);
        } else ikm = key.bytes;
        readsHeader = async () => {
          const section = await read(t.header.offset, t.header.length);
          const payload = section.subarray(ENVELOPE, ENVELOPE + view(section).getUint32(8, true));
          await decrypt(await hkdf(ikm, salt, 'JAZMIN/1/header'), payload, concat(fileId, section.subarray(0, 8), utf8.encode('header')));
          return true;
        };
      }
    } catch {
      return null; // a damaged key-slot section
    }
    try {
      const envelope = new Uint8Array(8);
      envelope[1] = 0x01; // codec 0, ENCRYPTED (7.4)
      view(envelope).setUint32(4, Math.max(0, stored.length - 28), true);
      return await decrypt(await hkdf(ikm, salt, 'JAZMIN/1/publisher/facts'), stored, concat(fileId, envelope, utf8.encode('publisher/facts')));
    } catch {
      if (!readsHeader) return false;
      try {
        return (await readsHeader()) ? false : null;
      } catch {
        return null; // the key doesn't read the header either: not this file's key
      }
    }
  }

  /** The payload of a section stored as is (the key slots are never encrypted or compressed), its CRC checked. */
  function plainPayload(section) {
    if (section.length < ENVELOPE || section[0] !== CODEC_NONE || section[1] !== 0) throw new JazminFormatError('A key-slot section must be stored as is');
    const v = view(section);
    const payload = section.subarray(ENVELOPE, ENVELOPE + v.getUint32(8, true));
    if (payload.length !== v.getUint32(8, true) || crc32(payload) !== v.getUint32(12, true)) throw new JazminFormatError('A key-slot section failed its CRC-32 check');
    return payload;
  }

  /** Facts: a JSON object of text values (6.9.3), or null. */
  function factsOf(bytes) {
    let value;
    try {
      value = parseJson(fromUtf8.decode(bytes), 'Facts', true);
    } catch {
      return null;
    }
    if (!value || typeof value !== 'object' || Array.isArray(value)) return null;
    for (const v of Object.values(value)) if (typeof v !== 'string') return null;
    return value;
  }

  // ---- a small, strict DER reader (6.9.4: no general X.509 processing) ----

  const DER = Object.freeze({
    BOOLEAN: 0x01, INTEGER: 0x02, BIT_STRING: 0x03, OCTET_STRING: 0x04, NULL: 0x05, OID: 0x06, UTF8: 0x0c,
    PRINTABLE: 0x13, IA5: 0x16, UTC_TIME: 0x17, GENERALIZED_TIME: 0x18, SEQUENCE: 0x30, SET: 0x31,
  });

  function derElement(buf, pos, end) {
    if (pos + 2 > end) throw new Error('DER: truncated');
    const tag = buf[pos];
    if ((tag & 0x1f) === 0x1f) throw new Error('DER: multi-byte tag');
    let length = buf[pos + 1];
    let body = pos + 2;
    if (length & 0x80) {
      const n = length & 0x7f;
      if (n === 0 || n > 4) throw new Error('DER: indefinite or oversized length');
      if (body + n > end || buf[body] === 0) throw new Error('DER: length is not minimal');
      length = 0;
      for (let i = 0; i < n; i++) length = length * 256 + buf[body + i];
      if (length < 0x80) throw new Error('DER: length is not minimal');
      body += n;
    }
    if (body + length > end) throw new Error('DER: truncated');
    return { tag, start: pos, body, end: body + length, buf };
  }

  class DerReader {
    constructor(buf, pos = 0, end = buf.length) {
      this.buf = buf;
      this.pos = pos;
      this.end = end;
    }

    static of(el) {
      return new DerReader(el.buf, el.body, el.end);
    }

    get more() {
      return this.pos < this.end;
    }

    peek() {
      return this.pos < this.end ? this.buf[this.pos] : -1;
    }

    next(tag) {
      const el = derElement(this.buf, this.pos, this.end);
      if (tag !== undefined && el.tag !== tag) throw new Error('DER: unexpected tag');
      this.pos = el.end;
      return el;
    }

    optional(tag) {
      return this.peek() === tag ? this.next(tag) : null;
    }

    sequence(tag = DER.SEQUENCE) {
      return DerReader.of(this.next(tag));
    }

    done() {
      if (this.pos !== this.end) throw new Error('DER: unexpected data');
    }
  }

  const derRaw = (el) => el.buf.subarray(el.start, el.end);
  const derContents = (el) => el.buf.subarray(el.body, el.end);

  function derOne(buf, tag) {
    const r = new DerReader(buf);
    const el = r.next(tag);
    r.done();
    return el;
  }

  function derOid(el) {
    if (el.tag !== DER.OID) throw new Error('DER: expected an object identifier');
    const b = derContents(el);
    if (b.length === 0) throw new Error('DER: empty object identifier');
    const arcs = [];
    let value = 0n;
    let started = false;
    for (let i = 0; i < b.length; i++) {
      if (!started && b[i] === 0x80) throw new Error('DER: object identifier is not minimal');
      started = true;
      value = (value << 7n) | BigInt(b[i] & 0x7f);
      if ((b[i] & 0x80) === 0) {
        if (arcs.length === 0) {
          const first = value < 40n ? 0n : value < 80n ? 1n : 2n;
          arcs.push(first, value - first * 40n);
        } else arcs.push(value);
        value = 0n;
        started = false;
      } else if (i === b.length - 1) throw new Error('DER: truncated object identifier');
    }
    return arcs.join('.');
  }

  function derInteger(el) {
    if (el.tag !== DER.INTEGER) throw new Error('DER: expected an integer');
    const b = derContents(el);
    if (b.length === 0) throw new Error('DER: empty integer');
    if (b.length > 1 && ((b[0] === 0 && b[1] < 0x80) || (b[0] === 0xff && b[1] >= 0x80))) throw new Error('DER: integer is not minimal');
    return b;
  }

  function derSmall(el) {
    const b = derInteger(el);
    if (b[0] & 0x80 || b.length > 6) throw new Error('DER: integer out of range');
    let n = 0;
    for (const x of b) n = n * 256 + x;
    return n;
  }

  function derBoolean(el) {
    const b = derContents(el);
    if (el.tag !== DER.BOOLEAN || b.length !== 1 || (b[0] !== 0 && b[0] !== 0xff)) throw new Error('DER: invalid boolean');
    return b[0] === 0xff;
  }

  function derBits(el) {
    const b = derContents(el);
    if (el.tag !== DER.BIT_STRING || b.length === 0 || b[0] > 7 || (b.length === 1 && b[0] !== 0)) throw new Error('DER: invalid bit string');
    const bytes = b.subarray(1);
    if (b[0] && bytes[bytes.length - 1] & ((1 << b[0]) - 1)) throw new Error('DER: bit string has unused bits set');
    return { unused: b[0], bytes };
  }

  function derOctets(el) {
    if (el.tag !== DER.OCTET_STRING) throw new Error('DER: expected an octet string');
    return derContents(el);
  }

  function derString(el) {
    const b = derContents(el);
    if (el.tag === DER.UTF8) return fromUtf8.decode(b);
    if (el.tag !== DER.PRINTABLE && el.tag !== DER.IA5) throw new Error('DER: unsupported string type');
    let s = '';
    for (const x of b) s += String.fromCharCode(x);
    return s;
  }

  /** UTCTime (YYMMDDHHMMSSZ) or GeneralizedTime (YYYYMMDDHHMMSS[.fff]Z), as milliseconds since 1970. */
  function derTime(el) {
    const s = derString({ ...el, tag: DER.IA5 });
    let m;
    let year;
    if (el.tag === DER.UTC_TIME && (m = /^(\d\d)(\d\d)(\d\d)(\d\d)(\d\d)(\d\d)Z$/.exec(s))) {
      year = Number(m[1]);
      year += year < 50 ? 2000 : 1900;
    } else if (el.tag === DER.GENERALIZED_TIME && (m = /^(\d{4})(\d\d)(\d\d)(\d\d)(\d\d)(\d\d)(?:\.(\d*[1-9]))?Z$/.exec(s))) {
      year = Number(m[1]);
    } else throw new Error('DER: invalid time');
    const ms = m[7] ? Math.floor(Number(`0.${m[7]}`) * 1000) : 0;
    const t = Date.UTC(year, Number(m[2]) - 1, Number(m[3]), Number(m[4]), Number(m[5]), Number(m[6]), ms);
    const d = new Date(t);
    if (d.getUTCMonth() !== Number(m[2]) - 1 || d.getUTCDate() !== Number(m[3]) || Number(m[4]) > 23 || Number(m[5]) > 59 || Number(m[6]) > 59) {
      throw new Error('DER: invalid time');
    }
    return t;
  }

  // ---- certificates (6.9.4) ----

  /** A certificate read with the strict DER reader: what the profile and the chains need. */
  function certificateOf(der) {
    const outer = new DerReader(der);
    const certEl = outer.next(DER.SEQUENCE);
    outer.done();
    const c = DerReader.of(certEl);
    const tbsEl = c.next(DER.SEQUENCE);
    const algorithm = c.sequence();
    const signatureAlgorithm = derOid(algorithm.next(DER.OID));
    algorithm.done();
    const signature = derBits(c.next(DER.BIT_STRING));
    if (signature.unused) throw new Error('certificate signature');
    c.done();
    const t = DerReader.of(tbsEl);
    let version = 1;
    const versionEl = t.optional(0xa0);
    if (versionEl) {
      const v = DerReader.of(versionEl);
      version = derSmall(v.next(DER.INTEGER)) + 1;
      v.done();
    }
    const serial = derInteger(t.next(DER.INTEGER));
    const inner = t.sequence();
    if (derOid(inner.next(DER.OID)) !== signatureAlgorithm) throw new Error('signature algorithms differ');
    inner.done();
    const issuer = derRaw(t.next(DER.SEQUENCE));
    const validity = t.sequence();
    const notBefore = derTime(validity.next());
    const notAfter = derTime(validity.next());
    validity.done();
    const subject = derRaw(t.next(DER.SEQUENCE));
    const spkiEl = t.next(DER.SEQUENCE);
    const spki = DerReader.of(spkiEl);
    const keyAlgorithm = spki.sequence();
    const keyOid = derOid(keyAlgorithm.next(DER.OID));
    const curve = keyAlgorithm.peek() === DER.OID ? derOid(keyAlgorithm.next(DER.OID)) : '';
    keyAlgorithm.done();
    derBits(spki.next(DER.BIT_STRING));
    spki.done();
    const extensions = new Map();
    const extensionsEl = t.optional(0xa3);
    if (extensionsEl) {
      const wrapper = DerReader.of(extensionsEl);
      const list = wrapper.sequence();
      wrapper.done();
      while (list.more) {
        const e = list.sequence();
        const id = derOid(e.next(DER.OID));
        let critical = false;
        if (e.peek() === DER.BOOLEAN) {
          critical = derBoolean(e.next(DER.BOOLEAN));
          if (!critical) throw new Error('DER: a default value is encoded');
        }
        const value = derOctets(e.next(DER.OCTET_STRING));
        e.done();
        if (extensions.has(id)) throw new Error(`extension ${id} twice`);
        extensions.set(id, { critical, value });
      }
    }
    t.done();
    return {
      raw: derRaw(certEl), tbs: derRaw(tbsEl), signatureAlgorithm, signature: signature.bytes, version, serialHex: toHex(serial),
      issuer, subject, notBefore, notAfter, spki: derRaw(spkiEl), keyAlgorithm: keyOid, curve, extensions, key: null, attributes: null,
    };
  }

  /** The certificate's key for WebCrypto (ECDSA P-256 or P-384), or null when it has none this reader can use. */
  function publicKeyOf(c) {
    const curve = c.keyAlgorithm === PS_OID.ecPublicKey ? (c.curve === PS_OID.p256 ? 'P-256' : c.curve === PS_OID.p384 ? 'P-384' : null) : null;
    c.key ??= curve
      ? subtle.importKey('spki', c.spki, { name: 'ECDSA', namedCurve: curve }, false, ['verify']).then((k) => ({ key: k, size: curve === 'P-256' ? 32 : 48 }), () => null)
      : Promise.resolve(null);
    return c.key;
  }

  /** ECDSA with this certificate's key over `data`: `signature` as r || s, or DER (der: true). */
  async function ecdsaVerifies(c, hash, data, signature, der = false) {
    const k = await publicKeyOf(c);
    if (!k) return false;
    try {
      const raw = der ? ecdsaRaw(signature, k.size) : signature;
      return raw !== null && await subtle.verify({ name: 'ECDSA', hash }, k.key, raw, data);
    } catch {
      return false;
    }
  }

  /** A DER ECDSA signature (SEQUENCE { r, s }) as r || s of `size` bytes each, or null. */
  function ecdsaRaw(der, size) {
    try {
      const r = new DerReader(der);
      const seq = r.sequence();
      r.done();
      const out = new Uint8Array(2 * size);
      for (let i = 0; i < 2; i++) {
        let n = derInteger(seq.next(DER.INTEGER));
        if (n[0] & 0x80) return null;
        while (n.length > 1 && n[0] === 0) n = n.subarray(1);
        if (n.length > size) return null;
        out.set(n, (i + 1) * size - n.length);
      }
      seq.done();
      return out;
    } catch {
      return null;
    }
  }

  function attributesOf(c) {
    if (c.attributes) return c.attributes;
    const result = new Map();
    const name = DerReader.of(derOne(c.subject, DER.SEQUENCE));
    while (name.more) {
      const set = name.sequence(DER.SET);
      while (set.more) {
        const pair = set.sequence();
        const id = derOid(pair.next(DER.OID));
        result.set(id, derString(pair.next()));
        pair.done();
      }
    }
    c.attributes = result;
    return result;
  }

  const extensionOf = (c, id) => c.extensions.get(id) ?? null;

  function subjectKeyIdOf(c) {
    const e = extensionOf(c, PS_OID.subjectKeyId);
    return e ? derOctets(derOne(e.value, DER.OCTET_STRING)) : null;
  }

  function authorityKeyIdOf(c) {
    const e = extensionOf(c, PS_OID.authorityKeyId);
    if (!e) return null;
    const keyId = DerReader.of(derOne(e.value, DER.SEQUENCE)).optional(0x80);
    return keyId ? derContents(keyId) : null;
  }

  function oidListOf(value, policies) {
    const list = [];
    const seq = DerReader.of(derOne(value, DER.SEQUENCE));
    while (seq.more) list.push(policies ? derOid(seq.sequence().next(DER.OID)) : derOid(seq.next(DER.OID)));
    return list;
  }

  /** The certificate's one extended key usage, or null. */
  function extendedKeyUsageOf(c) {
    const e = extensionOf(c, PS_OID.extKeyUsage);
    if (!e) return null;
    const list = oidListOf(e.value, false);
    return list.length === 1 ? list[0] : null;
  }

  function keyUsageBitsOf(value) {
    const { unused, bytes } = derBits(derOne(value, DER.BIT_STRING));
    const bits = [];
    for (let i = 0; i < bytes.length * 8 - unused; i++) if (bytes[i >> 3] & (0x80 >> (i & 7))) bits.push(i);
    return bits.join(',');
  }

  const kindTextOf = (value) => derString(derOne(value, DER.UTF8));

  /**
   * The profile's rows (6.9.4): a root and a cross-certificate P-384 signed with ecdsa-with-SHA384, path length 2; an
   * issuing certificate P-256 signed with ecdsa-with-SHA384, path length 0; leaves P-256 signed with ecdsa-with-SHA256
   * and one extended key usage. Only the listed extensions, with their criticality. A problem, or null.
   */
  function profileProblem(c, role, eku, ids) {
    try {
      if (c.version !== 3) return 'not X.509 v3';
      if (c.keyAlgorithm !== PS_OID.ecPublicKey || c.curve !== (role === 'root' || role === 'cross' ? PS_OID.p384 : PS_OID.p256)) return 'key';
      if (c.signatureAlgorithm !== (role === 'leaf' ? PS_OID.ecdsaSha256 : PS_OID.ecdsaSha384)) return 'signature algorithm';
      const publisher = role === 'leaf' && eku === ids.signing;
      for (const [id, e] of c.extensions) {
        let allowed;
        if (id === PS_OID.basicConstraints || id === PS_OID.keyUsage) allowed = e.critical;
        else if (id === PS_OID.extKeyUsage) allowed = role === 'leaf' && e.critical === (eku === PS_OID.timeStamping);
        else if (id === PS_OID.policies || id === PS_OID.subjectKeyId || id === PS_OID.authorityKeyId) allowed = !e.critical;
        else if (id === PS_OID.subjectAltName) allowed = publisher && !e.critical;
        else if (id === ids.kind) allowed = publisher && !e.critical && (kindTextOf(e.value) === 'company' || kindTextOf(e.value) === 'individual');
        else allowed = false;
        if (!allowed) return `extension ${id}`;
      }
      let ca = false;
      let pathLength = null;
      const basic = extensionOf(c, PS_OID.basicConstraints);
      if (basic) {
        const seq = DerReader.of(derOne(basic.value, DER.SEQUENCE));
        if (seq.peek() === DER.BOOLEAN) ca = derBoolean(seq.next(DER.BOOLEAN));
        if (seq.more) pathLength = derSmall(seq.next(DER.INTEGER));
        seq.done();
      }
      const usage = extensionOf(c, PS_OID.keyUsage);
      const bits = usage ? keyUsageBitsOf(usage.value) : null;
      if (role === 'leaf') {
        if (ca) return 'a leaf that is a CA';
        if (bits !== '0') return 'key usage';
        if (extendedKeyUsageOf(c) !== eku) return 'extended key usage';
      } else {
        if (!ca || pathLength !== (role === 'issuing' ? 0 : 2)) return 'basic constraints';
        if (bits !== '5,6') return 'key usage';
        if (!subjectKeyIdOf(c)) return 'subject key identifier';
      }
      if (role !== 'root' && !authorityKeyIdOf(c)) return 'authority key identifier';
      const policies = extensionOf(c, PS_OID.policies);
      if (!policies || !oidListOf(policies.value, true).includes(ids.policy)) return 'certificate policy';
      attributesOf(c);
      return null;
    } catch {
      return 'not in the profile';
    }
  }

  /** Whether `issuer` issued `child`: its name, its key identifier when the child names one, and its signature. */
  function issuedBy(ctx, issuer, child) {
    let known = ctx.issued.get(child);
    if (!known) ctx.issued.set(child, (known = new Map()));
    if (!known.has(issuer)) {
      known.set(issuer, (async () => {
        try {
          const aki = authorityKeyIdOf(child);
          const ski = subjectKeyIdOf(issuer);
          const hash = child.signatureAlgorithm === PS_OID.ecdsaSha256 ? 'SHA-256' : child.signatureAlgorithm === PS_OID.ecdsaSha384 ? 'SHA-384' : null;
          return equal(child.issuer, issuer.subject) && (aki === null || (ski !== null && equal(aki, ski))) && hash !== null
            && await ecdsaVerifies(issuer, hash, child.tbs, child.signature, true);
        } catch {
          return false;
        }
      })());
    }
    return known.get(issuer);
  }

  async function findIssuer(ctx, candidates, child) {
    for (const c of candidates) if (await issuedBy(ctx, c, child)) return c;
    return null;
  }

  /**
   * A chain as a signature lists it (6.9.4): the leaf, its issuing certificate, optionally a cross-certificate. Trusted
   * when it reaches a built-in root; `problem` when a trusted chain is outside the profile.
   */
  async function checkChain(ctx, listed, eku) {
    const leaf = listed[0];
    const untrusted = { trusted: false, problem: null, leaf, certificates: [leaf] };
    if (!ctx.ids || !eku || listed.length < 2 || listed.length > 3) return untrusted; // a self-signed certificate alone, or no chain the profile has
    const [, issuing, cross] = listed;
    if (!(await issuedBy(ctx, issuing, leaf))) return untrusted;
    const root = cross
      ? ((await issuedBy(ctx, cross, issuing)) ? await findIssuer(ctx, ctx.roots, cross) : null)
      : await findIssuer(ctx, ctx.roots, issuing);
    if (!root) return untrusted;
    const problem = profileProblem(leaf, 'leaf', eku, ctx.ids) ?? profileProblem(issuing, 'issuing', null, ctx.ids)
      ?? (cross ? profileProblem(cross, 'cross', null, ctx.ids) : null) ?? profileProblem(root, 'root', null, ctx.ids);
    return { trusted: true, problem, leaf, certificates: cross ? [leaf, issuing, cross, root] : [leaf, issuing, root] };
  }

  /** The chain of a certificate the block shares (6.9.6), its issuing and any cross-certificate found in the pool. */
  async function buildChain(ctx, leaf, pool, eku) {
    const issuing = await findIssuer(ctx, pool, leaf);
    if (!issuing) return checkChain(ctx, [leaf], eku);
    if (await findIssuer(ctx, ctx.roots, issuing)) return checkChain(ctx, [leaf, issuing], eku);
    const cross = await findIssuer(ctx, pool, issuing);
    return checkChain(ctx, cross ? [leaf, issuing, cross] : [leaf, issuing], eku);
  }

  const validAt = (chain, t) => chain.certificates.every((c) => t >= c.notBefore && t <= c.notAfter);

  /** A certificate's name in status answers and revocation lists (6.9.5): the issuing certificate's key, and the serial. */
  const certificateName = async (chain) => `${bytesToBase64Url(await sha256(chain.certificates[1].spki))}/${chain.certificates[0].serialHex}`;

  function identityOf(c, ids) {
    const a = attributesOf(c);
    let domain = null;
    const san = extensionOf(c, PS_OID.subjectAltName);
    if (san) {
      const names = DerReader.of(derOne(san.value, DER.SEQUENCE));
      while (names.more && domain === null) {
        const el = names.next();
        if (el.tag === 0x82) domain = derString({ ...el, tag: DER.IA5 }); // dNSName
      }
    }
    const kind = ids ? extensionOf(c, ids.kind) : null;
    return {
      name: a.get(PS_OID.commonName) ?? null,
      organization: a.get(PS_OID.organization) ?? null,
      registration: a.get(PS_OID.organizationIdentifier) ?? null,
      country: a.get(PS_OID.country) ?? null,
      domain,
      kind: kind ? kindTextOf(kind.value) : null,
    };
  }

  // ---- time, the log and status (6.9.5) ----

  /**
   * An RFC 3161 token over SHA-256(value) by a time-stamping certificate whose chain is trusted, with id-jazmin-policy:
   * the time it proves (milliseconds), or null. CMS SignedData with one signer, read with the strict DER reader.
   */
  async function timestampOf(ctx, token, value, pool) {
    try {
      const top = new DerReader(token);
      const info = top.sequence();
      top.done();
      if (derOid(info.next(DER.OID)) !== PS_OID.signedData) return null;
      const explicit = DerReader.of(info.next(0xa0));
      info.done();
      const sd = explicit.sequence();
      explicit.done();
      sd.next(DER.INTEGER); // version
      sd.next(DER.SET); // digestAlgorithms
      const encap = sd.sequence();
      if (derOid(encap.next(DER.OID)) !== PS_OID.tstInfo) return null;
      const wrapped = DerReader.of(encap.next(0xa0));
      encap.done();
      const eContent = derOctets(wrapped.next(DER.OCTET_STRING));
      wrapped.done();
      const own = [];
      const certificatesEl = sd.optional(0xa0);
      if (certificatesEl) for (const r = DerReader.of(certificatesEl); r.more;) own.push(certificateOf(derRaw(r.next(DER.SEQUENCE))));
      sd.optional(0xa1); // revocation information: not used
      const signers = DerReader.of(sd.next(DER.SET));
      sd.done();
      const si = signers.sequence();
      if (signers.more) return null; // one signer
      si.next(DER.INTEGER); // version
      let isSigner;
      if (si.peek() === DER.SEQUENCE) {
        const ias = si.sequence();
        const issuerName = derRaw(ias.next(DER.SEQUENCE));
        const serial = toHex(derInteger(ias.next(DER.INTEGER)));
        ias.done();
        isSigner = (c) => equal(c.issuer, issuerName) && c.serialHex === serial;
      } else {
        const id = derContents(si.next(0x80));
        isSigner = (c) => {
          const ski = subjectKeyIdOf(c);
          return ski !== null && equal(ski, id);
        };
      }
      if (!sha256AlgorithmIn(si.sequence())) return null;
      const attributesEl = si.next(0xa0);
      const signatureAlgorithm = si.sequence();
      if (derOid(signatureAlgorithm.next(DER.OID)) !== PS_OID.ecdsaSha256) return null;
      signatureAlgorithm.done();
      const signature = derOctets(si.next(DER.OCTET_STRING));
      si.optional(0xa1); // unsigned attributes
      si.done();

      const attrs = new Map();
      for (const r = DerReader.of(attributesEl); r.more;) {
        const a = r.sequence();
        const type = derOid(a.next(DER.OID));
        const values = DerReader.of(a.next(DER.SET));
        a.done();
        const v = values.next();
        if (values.more || attrs.has(type)) return null;
        attrs.set(type, v);
      }
      if (derOid(attrs.get(PS_OID.contentType)) !== PS_OID.tstInfo) return null;
      if (!equal(derOctets(attrs.get(PS_OID.messageDigest)), await sha256(eContent))) return null;
      // signingCertificateV2: the first ESSCertIDv2 names the signer's certificate by its SHA-256
      const essIds = DerReader.of(attrs.get(PS_OID.signingCertificateV2)).sequence();
      const first = essIds.sequence();
      if (first.peek() === DER.SEQUENCE && !sha256AlgorithmIn(first.sequence())) return null;
      const certHash = derOctets(first.next(DER.OCTET_STRING));
      const candidates = [...pool, ...own];
      let signer = null;
      for (const c of candidates) if (isSigner(c) && equal(await sha256(c.raw), certHash)) signer = signer ?? c;
      if (!signer) return null;
      const signedAttributes = derRaw(attributesEl).slice();
      signedAttributes[0] = DER.SET; // signed as a SET OF, stored as [0] IMPLICIT
      if (!(await ecdsaVerifies(signer, 'SHA-256', signedAttributes, signature, true))) return null;

      const tr = new DerReader(eContent);
      const tst = tr.sequence();
      tr.done();
      if (derSmall(tst.next(DER.INTEGER)) !== 1) return null;
      if (derOid(tst.next(DER.OID)) !== ctx.ids.policy) return null;
      const imprint = tst.sequence();
      if (!sha256AlgorithmIn(imprint.sequence())) return null;
      if (!equal(derOctets(imprint.next(DER.OCTET_STRING)), await sha256(value))) return null;
      imprint.done();
      derInteger(tst.next(DER.INTEGER)); // serial number
      const at = derTime(tst.next(DER.GENERALIZED_TIME));
      const chain = await buildChain(ctx, signer, candidates, PS_OID.timeStamping);
      return chain.trusted && !chain.problem && validAt(chain, at) ? at : null;
    } catch {
      return null;
    }
  }

  function sha256AlgorithmIn(r) {
    if (derOid(r.next(DER.OID)) !== PS_OID.sha256) return false;
    r.optional(DER.NULL);
    r.done();
    return true;
  }

  /**
   * A C2SP checkpoint signed (type 0x02: DER ECDSA over SHA-256 of the note's text) by a trusted log certificate's key,
   * valid at `at`, whose commonName is the origin and the key name: { size, root }, or null.
   */
  async function checkpointOf(ctx, note, pool, at) {
    const split = note.indexOf('\n\n');
    if (split < 0) return null;
    const body = note.slice(0, split + 1);
    const lines = body.slice(0, -1).split('\n');
    if (lines.length < 3 || !/^\d+$/.test(lines[1])) return null;
    const textBytes = utf8.encode(body);
    let verified = false;
    for (const log of pool) {
      if (verified || extendedKeyUsageOf(log) !== ctx.ids.log) continue;
      const chain = await buildChain(ctx, log, pool, ctx.ids.log);
      if (!chain.trusted || chain.problem || !validAt(chain, at)) continue;
      const name = attributesOf(log).get(PS_OID.commonName);
      if (lines[0] !== name) continue;
      const id = (await sha256(log.spki)).subarray(0, 4);
      for (const line of note.slice(split + 2).split('\n')) {
        const fields = line.split(' ');
        if (fields.length !== 3 || fields[0] !== '\u2014' || fields[1] !== name) continue;
        const sig = strictBase64(fields[2]);
        if (sig && sig.length > 4 && equal(sig.subarray(0, 4), id) && await ecdsaVerifies(log, 'SHA-256', textBytes, sig.subarray(4), true)) verified = true;
      }
    }
    if (!verified) return null;
    const root = strictBase64(lines[2]);
    return root?.length === 32 ? { size: BigInt(lines[1]), root } : null;
  }

  /** A receipt (C2SP tlog-proof@v1) for this entry: the index it proves, or -1. */
  async function receiptIndex(ctx, receiptText, entry, pool, at) {
    let pos = 0;
    const line = () => {
      const nl = receiptText.indexOf('\n', pos);
      if (nl < 0) throw new Error('the receipt ends early');
      const l = receiptText.slice(pos, nl);
      pos = nl + 1;
      return l;
    };
    try {
      if (line() !== 'c2sp.org/tlog-proof@v1') return -1;
      let l = line();
      if (l.startsWith('extra ')) l = line();
      if (!/^index \d+$/.test(l)) return -1;
      const index = BigInt(l.slice(6));
      const proof = [];
      while ((l = line()).length > 0) {
        const hash = strictBase64(l);
        if (!hash) return -1;
        proof.push(hash);
      }
      const cp = await checkpointOf(ctx, receiptText.slice(pos), pool, at);
      return cp && (await inclusionHolds(index, cp.size, await sha256(new Uint8Array([0]), entry), proof, cp.root)) ? Number(index) : -1;
    } catch {
      return -1;
    }
  }

  /** RFC 9162 section 2.1.3.2: whether `proof` places the leaf at `index` in a tree of `size` with this root. */
  async function inclusionHolds(index, size, leafHash, proof, root) {
    if (index >= size) return false;
    const one = new Uint8Array([1]);
    let fn = index;
    let sn = size - 1n;
    let r = leafHash;
    for (const p of proof) {
      if (p.length !== 32 || sn === 0n) return false;
      if ((fn & 1n) === 1n || fn === sn) {
        r = await sha256(one, p, r);
        while ((fn & 1n) === 0n && fn !== 0n) {
          fn >>= 1n;
          sn >>= 1n;
        }
      } else r = await sha256(one, r, p);
      fn >>= 1n;
      sn >>= 1n;
    }
    return sn === 0n && equal(r, root);
  }

  /**
   * A compact JWS (ES256) from a trusted certificate with this extended key usage, valid at the payload's time, which is
   * not after the time of verifying. x5t#S256 names the certificate, which is in x5c or among the block's certificates.
   */
  async function jwsPayload(ctx, jwsText, eku, timeField, pool) {
    const parts = jwsText.split('.');
    if (parts.length !== 3 || !parts.every((p) => /^[A-Za-z0-9_-]+$/.test(p))) return null;
    try {
      const header = parseJson(fromUtf8.decode(base64UrlToBytes(parts[0])), 'JWS header', true);
      const thumbprint = header?.['x5t#S256'];
      if (header?.alg !== 'ES256' || typeof thumbprint !== 'string') return null;
      const chains = [];
      if (Array.isArray(header.x5c)) chains.push(await checkChain(ctx, header.x5c.map((c) => certificateOf(strictBase64(c) ?? new Uint8Array(0))), eku));
      else {
        for (const c of pool) if (bytesToBase64Url(await sha256(c.raw)) === thumbprint) chains.push(await buildChain(ctx, c, pool, eku));
      }
      const input = utf8.encode(`${parts[0]}.${parts[1]}`);
      const signature = base64UrlToBytes(parts[2]);
      for (const chain of chains) {
        if (!chain.trusted || chain.problem || bytesToBase64Url(await sha256(chain.leaf.raw)) !== thumbprint) continue;
        if (!(await ecdsaVerifies(chain.leaf, 'SHA-256', input, signature))) continue;
        const payload = parseJson(fromUtf8.decode(base64UrlToBytes(parts[1])), 'JWS payload', true);
        const t = rfc3339Of(payload?.[timeField]);
        return t !== null && validAt(chain, t) && t <= ctx.at ? payload : null;
      }
    } catch {
      // not a statement this reader can rely on
    }
    return null;
  }

  /**
   * A status answer (6.9.5) about this document and the publisher's certificate, for this nonce: { status, from, time,
   * revokedFrom }, or null when it doesn't verify or lacks a required field (it is then ignored).
   */
  async function statusAnswerOf(ctx, jwsText, pool, expect) {
    const p = ctx.ids ? await jwsPayload(ctx, jwsText, ctx.ids.status, 'time', pool) : null;
    if (!p || !PS_STATUSES.has(p.status) || p.digest !== expect.d || p.code !== expect.code || p.nonce !== expect.nonce) return null;
    if (typeof p.nonce !== 'string' || !/^[A-Za-z0-9_-]+$/.test(p.nonce) || base64UrlToBytes(p.nonce).length < 16) return null;
    if (certificateNameOf(p.certificate) !== expect.certificate) return null;
    const from = p.from === undefined || p.from === null ? null : rfc3339Of(p.from);
    if (from === null && (p.status !== 'valid' || (p.from !== undefined && p.from !== null))) return null; // from is REQUIRED with revoked, withdrawn and superseded
    return { status: p.status, from, time: rfc3339Of(p.time), revokedFrom: p.status === 'revoked' ? from : null };
  }

  /** A revocation list (6.9.5): { issued, revoked: Map(name, from) }, or null when it doesn't verify. */
  async function revocationListOf(ctx, jwsText) {
    const p = ctx.ids ? await jwsPayload(ctx, jwsText, ctx.ids.status, 'issued', []) : null;
    if (!p || !Array.isArray(p.revoked)) return null;
    const revoked = new Map();
    for (const entry of p.revoked) {
      const name = certificateNameOf(entry?.certificate);
      const from = rfc3339Of(entry?.from);
      if (name === null || from === null) return null;
      revoked.set(name, Math.min(from, revoked.get(name) ?? Infinity));
    }
    return { issued: rfc3339Of(p.issued), revoked };
  }

  const certificateNameOf = (c) => (typeof c?.issuer === 'string' && typeof c?.serial === 'string' ? `${c.issuer}/${c.serial}` : null);

  function rfc3339Of(s) {
    if (typeof s !== 'string' || !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z$/.test(s)) return null;
    const t = Date.parse(s);
    return Number.isFinite(t) ? t : null;
  }

  /** A time of the result (RFC 3339, UTC), always with its milliseconds: text of one length, which sorts by time. */
  function isoTime(ms) {
    const d = new Date(Number(ms));
    return Number.isFinite(d.getTime()) ? d.toISOString() : null;
  }

  /** Standard base64 with padding, strictly: bytes, or null. */
  function strictBase64(s) {
    if (typeof s !== 'string' || s.length % 4 !== 0 || !/^[A-Za-z0-9+/]*={0,2}$/.test(s)) return null;
    return base64ToBytes(s);
  }

  const API_PUBLISHER = { verifyPublisher };

  global.JazminBrowser = { ...API_CORE, ...API_SHAPES, ...API_WRITER, ...API_QUERIES, ...API_PUBLISHER };
})(globalThis);
