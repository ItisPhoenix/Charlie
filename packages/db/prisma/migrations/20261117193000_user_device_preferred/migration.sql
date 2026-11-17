-- CreateTable
CREATE TABLE "user_device_preferences" (
    "userId" TEXT NOT NULL,
    "deviceId" TEXT NOT NULL,
    "updatedAt" TIMESTAMP(3) NOT NULL,

    CONSTRAINT "user_device_preferences_pkey" PRIMARY KEY ("userId")
);
